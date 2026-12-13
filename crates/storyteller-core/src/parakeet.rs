use crate::{
    contextual_transcript::{normalize_timed_words, text_identity},
    TimedWord, Transcript,
};

/// Largest Parakeet input window: 20 s owned audio plus 2 × 2.5 s context.
pub const PARAKEET_MAX_CHUNK_MS: u64 = 25_000;
pub const PARAKEET_LANGUAGE: &str = "en";
// parakeet-cli --print-segments reports token timing in 10 ms mel frames.
const TOKEN_UNIT_MS: u64 = 10;

pub fn validate_parakeet_language(language: &str) -> Result<(), String> {
    let language = language.trim().to_ascii_lowercase();
    if language == PARAKEET_LANGUAGE {
        Ok(())
    } else {
        Err(format!(
            "Transcription is English-only (en); requested language: {language}."
        ))
    }
}

/// Splits one Parakeet CLI stderr stream into per-input sections. The CLI
/// announces each input with a "Processing file:" line before decoding it.
pub fn split_parakeet_sections(stderr: &str) -> Vec<&str> {
    let mut sections = Vec::new();
    let mut start: Option<usize> = None;
    let mut offset = 0;
    for line in stderr.split_inclusive('\n') {
        if line.starts_with("Processing file: ") {
            if let Some(previous) = start.replace(offset) {
                sections.push(&stderr[previous..offset]);
            }
        }
        offset += line.len();
    }
    if let Some(start) = start {
        sections.push(&stderr[start..]);
    }
    sections
}

struct ParakeetToken {
    start_ms: u64,
    end_ms: u64,
    word_start: bool,
    text: String,
}

fn integer_field(line: &str, key: &str) -> Option<u64> {
    let start = line.find(key)? + key.len();
    let rest = line[start..].trim_start();
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

fn parse_token_line(line: &str) -> Option<ParakeetToken> {
    let start_ms = integer_field(line, " t0=")?;
    let end_ms = integer_field(line, " t1=")?;
    let word_marker = line.find(" word_start=")? + " word_start=".len();
    let flag = line[word_marker..].trim_start();
    let word_start = flag.starts_with("true");
    let quoted = flag
        .strip_prefix("true")
        .or_else(|| flag.strip_prefix("false"))?
        .trim_start();
    if !quoted.starts_with('"') {
        return None;
    }
    let last_quote = quoted.rfind('"')?;
    if last_quote < 1 {
        return None;
    }
    let text = &quoted[1..last_quote];
    let text = text.strip_prefix('▁').unwrap_or(text);
    Some(ParakeetToken {
        start_ms: start_ms * TOKEN_UNIT_MS,
        end_ms: end_ms * TOKEN_UNIT_MS,
        word_start,
        text: text.to_string(),
    })
}

fn segment_text(section: &str) -> Option<&str> {
    let line = section.lines().find(|line| line.starts_with("Segment "))?;
    let start = line.find("] \"")? + 3;
    let last = line.rfind('"')?;
    if last < start {
        return None;
    }
    Some(&line[start..last])
}

/// Reads TDT token timings without inventing missing timestamps. Silence is a
/// valid input; speech must have complete English word timing.
pub fn parse_parakeet_words(section: &str, duration_ms: u64) -> Result<Vec<TimedWord>, String> {
    if duration_ms == 0 || duration_ms > PARAKEET_MAX_CHUNK_MS {
        return Err("Parakeet audio input must be positive and at most 25 seconds.".into());
    }
    let declared = section
        .lines()
        .find_map(|line| {
            let count = line.strip_prefix("Tokens [")?.split(']').next()?;
            count.parse::<usize>().ok()
        })
        .ok_or("Parakeet returned no token block for this input.")?;
    let tokens: Vec<ParakeetToken> = section
        .lines()
        .filter(|line| line.starts_with("  ["))
        .map(parse_token_line)
        .collect::<Option<Vec<_>>>()
        .ok_or("Parakeet returned an unreadable token line.")?;
    if tokens.len() != declared {
        return Err(format!(
            "Parakeet declared {declared} tokens but returned {}.",
            tokens.len()
        ));
    }
    if tokens.is_empty() {
        if segment_text(section).is_some_and(|text| !text.trim().is_empty()) {
            return Err("Parakeet returned transcript text without timed tokens.".into());
        }
        return Ok(Vec::new());
    }

    let mut words = Vec::new();
    for token in &tokens {
        if token.start_ms > duration_ms + TOKEN_UNIT_MS || token.end_ms < token.start_ms {
            return Err("Parakeet token timing falls outside the audio clip.".into());
        }
        match token.word_start {
            true => words.push((token.start_ms, token.end_ms, token.text.clone())),
            false => match words.last_mut() {
                Some(word) => {
                    word.1 = word.1.max(token.end_ms);
                    word.2.push_str(&token.text);
                }
                None => return Err("Parakeet began a clip without a word-start token.".into()),
            },
        }
    }
    // A lone ▁ word-start token (vocab id 7863) opens an empty word that the
    // following fragments fill — digit runs like "12:30" tokenize this way.
    // A word that stays empty carries no text and must not become a TimedWord.
    words.retain(|(_, _, text)| !text.trim().is_empty());

    let mut previous_start = 0u64;
    let mut timed = Vec::with_capacity(words.len());
    for (start_ms, end_ms, text) in words {
        if start_ms < previous_start {
            return Err("Parakeet word timings are not monotonic.".into());
        }
        let start_ms = start_ms.min(duration_ms);
        let end_ms = end_ms.min(duration_ms);
        if end_ms < start_ms {
            return Err("Parakeet word ends before it starts.".into());
        }
        previous_start = start_ms;
        timed.push(TimedWord {
            start_ms,
            end_ms,
            text: text.trim().into(),
        });
    }
    if let Some(text) = segment_text(section) {
        if !text.trim().is_empty() {
            let joined = timed
                .iter()
                .map(|word| word.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            if text_identity(&joined) != text_identity(text) {
                return Err(
                    "Parakeet word timestamps do not cover the complete transcript text.".into(),
                );
            }
        }
    }
    normalize_timed_words(&timed, Some(PARAKEET_LANGUAGE.into()))?;
    Ok(timed)
}

/// Converts validated native words into phrase-level alignment input.
pub fn parse_parakeet_transcript(section: &str, duration_ms: u64) -> Result<Transcript, String> {
    let words = parse_parakeet_words(section, duration_ms)?;
    let language = if words.is_empty() {
        None
    } else {
        Some(PARAKEET_LANGUAGE.into())
    };
    normalize_timed_words(&words, language)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Captured from parakeet-cli (whisper.cpp b5130) decoding a 3.845 s English clip.
    fn section() -> String {
        [
            r"Processing file: C:\audio\chunk-00000.wav",
            r"read_audio_data: reading audio data from 'C:\audio\chunk-00000.wav' ...",
            r"Segments (1):",
            r#"Segment 0: [0 -> 385] "Ask not what your country can do for you, ask what you can do for your country.""#,
            r"Tokens [27]:",
            r#"  [ 0] id=  346 frame=  0 dur_idx= 3 dur_val= 3 p=0.9971 plog=-0.0029 t0=   0 t1=  24 word_start=true "▁A""#,
            r#"  [ 1] id=  583 frame=  3 dur_idx= 3 dur_val= 3 p=1.0000 plog=-0.0000 t0=  24 t1=  48 word_start=false "sk""#,
            r#"  [ 2] id= 1491 frame=  6 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0=  48 t1=  64 word_start=true "▁not""#,
            r#"  [ 3] id= 3470 frame=  8 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0=  64 t1=  80 word_start=true "▁what""#,
            r#"  [ 4] id= 3629 frame= 10 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0=  80 t1=  96 word_start=true "▁your""#,
            r#"  [ 5] id=  867 frame= 12 dur_idx= 1 dur_val= 1 p=0.9999 plog=-0.0001 t0=  96 t1= 104 word_start=true "▁co""#,
            r#"  [ 6] id=  331 frame= 13 dur_idx= 1 dur_val= 1 p=1.0000 plog=0.0000 t0= 104 t1= 112 word_start=false "un""#,
            r#"  [ 7] id=  958 frame= 14 dur_idx= 1 dur_val= 1 p=1.0000 plog=0.0000 t0= 112 t1= 120 word_start=false "tr""#,
            r#"  [ 8] id= 7893 frame= 15 dur_idx= 1 dur_val= 1 p=1.0000 plog=0.0000 t0= 120 t1= 128 word_start=false "y""#,
            r#"  [ 9] id= 2059 frame= 16 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0= 128 t1= 144 word_start=true "▁can""#,
            r#"  [10] id=  458 frame= 18 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0= 144 t1= 160 word_start=true "▁do""#,
            r#"  [11] id=  509 frame= 20 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0= 160 t1= 176 word_start=true "▁for""#,
            r#"  [12] id= 1180 frame= 22 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0= 176 t1= 192 word_start=true "▁you""#,
            r#"  [13] id= 7877 frame= 24 dur_idx= 2 dur_val= 2 p=0.6280 plog=-0.4653 t0= 192 t1= 192 word_start=false ",""#,
            r#"  [14] id=  279 frame= 26 dur_idx= 2 dur_val= 2 p=0.9965 plog=-0.0035 t0= 208 t1= 224 word_start=true "▁a""#,
            r#"  [15] id=  583 frame= 28 dur_idx= 2 dur_val= 2 p=1.0000 plog=0.0000 t0= 224 t1= 240 word_start=false "sk""#,
            r#"  [16] id= 3470 frame= 30 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0= 240 t1= 256 word_start=true "▁what""#,
            r#"  [17] id= 1180 frame= 32 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0= 256 t1= 272 word_start=true "▁you""#,
            r#"  [18] id= 2059 frame= 34 dur_idx= 1 dur_val= 1 p=1.0000 plog=-0.0000 t0= 272 t1= 280 word_start=true "▁can""#,
            r#"  [19] id=  458 frame= 35 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0= 280 t1= 296 word_start=true "▁do""#,
            r#"  [20] id=  509 frame= 37 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0= 296 t1= 312 word_start=true "▁for""#,
            r#"  [21] id= 3629 frame= 39 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0= 312 t1= 328 word_start=true "▁your""#,
            r#"  [22] id=  867 frame= 41 dur_idx= 1 dur_val= 1 p=0.9999 plog=-0.0001 t0= 328 t1= 336 word_start=true "▁co""#,
            r#"  [23] id=  331 frame= 42 dur_idx= 1 dur_val= 1 p=1.0000 plog=0.0000 t0= 336 t1= 344 word_start=false "un""#,
            r#"  [24] id=  958 frame= 43 dur_idx= 1 dur_val= 1 p=1.0000 plog=0.0000 t0= 344 t1= 352 word_start=false "tr""#,
            r#"  [25] id= 7893 frame= 44 dur_idx= 2 dur_val= 2 p=1.0000 plog=0.0000 t0= 352 t1= 368 word_start=false "y""#,
            r#"  [26] id= 7883 frame= 46 dur_idx= 1 dur_val= 1 p=0.9947 plog=-0.0054 t0= 368 t1= 368 word_start=false "." "#,
        ]
        .join("\n")
    }

    // Captured from parakeet-cli (whisper.cpp b5130) decoding an 8.29 s clip.
    // Token 18 is a lone ▁ word-start token; fragments fill it into "12:30".
    fn numeric_section() -> String {
        [
            r"Processing file: C:\audio\tts.wav",
            r"read_audio_data: reading audio data from 'C:\audio\tts.wav' ...",
            r"Segments (1):",
            r#"Segment 0: [0 -> 829] "He said, the lighthouse is gone, and left. It was 12:30 p.m., really? ABC""#,
            r"Tokens [34]:",
            r#"  [ 0] id= 1876 frame=  0 dur_idx= 4 dur_val= 4 p=0.9986 plog=-0.0014 t0=   0 t1=  32 word_start=true "▁He""#,
            r#"  [ 1] id= 5635 frame=  4 dur_idx= 4 dur_val= 4 p=1.0000 plog=-0.0000 t0=  32 t1=  64 word_start=true "▁said""#,
            r#"  [ 2] id= 7877 frame=  8 dur_idx= 3 dur_val= 3 p=0.9374 plog=-0.0647 t0=  64 t1=  64 word_start=false ",""#,
            r#"  [ 3] id=  506 frame= 11 dur_idx= 3 dur_val= 3 p=0.5724 plog=-0.5580 t0=  88 t1= 112 word_start=true "▁the""#,
            r#"  [ 4] id= 3036 frame= 14 dur_idx= 2 dur_val= 2 p=0.9959 plog=-0.0041 t0= 112 t1= 128 word_start=true "▁lig""#,
            r#"  [ 5] id=  988 frame= 16 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0= 128 t1= 144 word_start=false "ht""#,
            r#"  [ 6] id=  539 frame= 18 dur_idx= 2 dur_val= 2 p=0.9999 plog=-0.0001 t0= 144 t1= 160 word_start=false "ho""#,
            r#"  [ 7] id= 1163 frame= 20 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0= 160 t1= 176 word_start=false "use""#,
            r#"  [ 8] id=  508 frame= 22 dur_idx= 3 dur_val= 3 p=1.0000 plog=-0.0000 t0= 176 t1= 200 word_start=true "▁is""#,
            r#"  [ 9] id=  317 frame= 25 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0= 200 t1= 216 word_start=true "▁g""#,
            r#"  [10] id= 1116 frame= 27 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0= 216 t1= 232 word_start=false "one""#,
            r#"  [11] id= 7877 frame= 29 dur_idx= 4 dur_val= 4 p=0.9126 plog=-0.0915 t0= 232 t1= 232 word_start=false ",""#,
            r#"  [12] id=  575 frame= 33 dur_idx= 4 dur_val= 4 p=0.9981 plog=-0.0020 t0= 264 t1= 296 word_start=true "▁and""#,
            r#"  [13] id=  481 frame= 37 dur_idx= 4 dur_val= 4 p=1.0000 plog=-0.0000 t0= 296 t1= 328 word_start=true "▁le""#,
            r#"  [14] id= 1106 frame= 41 dur_idx= 3 dur_val= 3 p=1.0000 plog=0.0000 t0= 328 t1= 352 word_start=false "ft""#,
            r#"  [15] id= 7883 frame= 44 dur_idx= 4 dur_val= 4 p=0.9966 plog=-0.0034 t0= 352 t1= 352 word_start=false "." "#,
            r#"  [16] id= 2336 frame= 48 dur_idx= 3 dur_val= 3 p=0.9968 plog=-0.0032 t0= 384 t1= 408 word_start=true "▁It""#,
            r#"  [17] id=  924 frame= 51 dur_idx= 3 dur_val= 3 p=0.9999 plog=-0.0001 t0= 408 t1= 432 word_start=true "▁was""#,
            r#"  [18] id= 7863 frame= 54 dur_idx= 1 dur_val= 1 p=0.9837 plog=-0.0164 t0= 432 t1= 440 word_start=true "▁""#,
            r#"  [19] id=  235 frame= 55 dur_idx= 2 dur_val= 2 p=0.9999 plog=-0.0001 t0= 440 t1= 456 word_start=false "1""#,
            r#"  [20] id=  236 frame= 57 dur_idx= 2 dur_val= 2 p=1.0000 plog=-0.0000 t0= 456 t1= 472 word_start=false "2""#,
            r#"  [21] id= 8033 frame= 59 dur_idx= 1 dur_val= 1 p=0.8607 plog=-0.1500 t0= 472 t1= 472 word_start=false ":""#,
            r#"  [22] id=  237 frame= 60 dur_idx= 2 dur_val= 2 p=0.9996 plog=-0.0004 t0= 480 t1= 496 word_start=false "3""#,
            r#"  [23] id=  234 frame= 62 dur_idx= 1 dur_val= 1 p=0.7144 plog=-0.3363 t0= 496 t1= 504 word_start=false "0""#,
            r#"  [24] id=  278 frame= 65 dur_idx= 2 dur_val= 2 p=0.7979 plog=-0.2258 t0= 520 t1= 536 word_start=true "▁p""#,
            r#"  [25] id= 7883 frame= 67 dur_idx= 2 dur_val= 2 p=0.4313 plog=-0.8409 t0= 536 t1= 536 word_start=false "." "#,
            r#"  [26] id= 7875 frame= 69 dur_idx= 1 dur_val= 1 p=1.0000 plog=-0.0000 t0= 552 t1= 560 word_start=false "m""#,
            r#"  [27] id= 7883 frame= 70 dur_idx= 1 dur_val= 1 p=0.9562 plog=-0.0448 t0= 560 t1= 560 word_start=false "." "#,
            r#"  [28] id= 7877 frame= 71 dur_idx= 2 dur_val= 2 p=0.5333 plog=-0.6287 t0= 560 t1= 560 word_start=false ",""#,
            r#"  [29] id= 5600 frame= 73 dur_idx= 4 dur_val= 4 p=0.9981 plog=-0.0019 t0= 584 t1= 616 word_start=true "▁really""#,
            r#"  [30] id= 7956 frame= 80 dur_idx= 4 dur_val= 4 p=0.8991 plog=-0.1064 t0= 616 t1= 616 word_start=false "?" "#,
            r#"  [31] id=  346 frame= 84 dur_idx= 2 dur_val= 2 p=0.9683 plog=-0.0322 t0= 672 t1= 688 word_start=true "▁A""#,
            r#"  [32] id= 7963 frame= 88 dur_idx= 2 dur_val= 2 p=0.8663 plog=-0.1435 t0= 704 t1= 720 word_start=false "B""#,
            r#"  [33] id= 7960 frame= 92 dur_idx= 3 dur_val= 3 p=0.9951 plog=-0.0049 t0= 736 t1= 760 word_start=false "C""#,
        ]
        .join("\n")
    }

    #[test]
    fn lone_boundary_token_starts_a_word_that_fragments_fill() {
        let words = parse_parakeet_words(&numeric_section(), 8_300).unwrap();
        assert_eq!(words.len(), 14);
        let numeric = words
            .iter()
            .find(|word| word.text == "12:30")
            .expect("digit run");
        assert_eq!((numeric.start_ms, numeric.end_ms), (4320, 5040));
    }

    #[test]
    fn groups_token_fragments_into_timed_words() {
        let words = parse_parakeet_words(&section(), 3_845).unwrap();
        assert_eq!(words.len(), 17);
        assert_eq!(words[0].text, "Ask");
        assert_eq!((words[0].start_ms, words[0].end_ms), (0, 480));
        assert_eq!(words[1].text, "not");
        assert_eq!((words[4].start_ms, words[4].end_ms), (960, 1280));
        assert_eq!(words[16].text, "country.");
        assert_eq!((words[16].start_ms, words[16].end_ms), (3280, 3680));
    }

    #[test]
    fn collapses_punctuation_into_the_preceding_word() {
        let words = parse_parakeet_words(&section(), 3_845).unwrap();
        assert_eq!(words[8].text, "you,");
        assert_eq!(words[8].end_ms, 1920);
        assert_eq!(words[16].text, "country.");
        assert_eq!(words[16].end_ms, 3680);
    }

    #[test]
    fn accepts_silence_without_inventing_text_or_timing() {
        let silence = "Processing file: x.wav\nSegments (0):\nTokens [0]:\n";
        assert!(parse_parakeet_transcript(silence, 1_000)
            .unwrap()
            .segments
            .is_empty());
    }

    #[test]
    fn rejects_failed_reads_unreadable_lines_and_drift() {
        assert!(parse_parakeet_words(
            "Processing file: x\nerror: failed to read audio file",
            1_000
        )
        .is_err());
        let broken = section().replace("t0=   0", "t0=oops");
        assert!(parse_parakeet_words(&broken, 3_845).is_err());
        let drift = section().replace(
            "ask what you can do for your country.",
            "ask what you can do for your country! extra words here",
        );
        assert!(parse_parakeet_words(&drift, 3_845).is_err());
        let truncated = section().replace("Tokens [27]:", "Tokens [3]:");
        assert!(parse_parakeet_words(&truncated, 3_845).is_err());
    }

    #[test]
    fn rejects_non_english_requests() {
        for language in ["de", "fr", "es", "auto", ""] {
            assert!(validate_parakeet_language(language).is_err());
        }
        assert!(validate_parakeet_language("EN").is_ok());
    }

    #[test]
    fn rejects_oversize_clips() {
        assert!(parse_parakeet_words(&section(), 25_001).is_err());
    }

    #[test]
    fn sections_follow_cli_file_markers() {
        let two = format!("{}\n{}", section(), section());
        let sections = split_parakeet_sections(&two);
        assert_eq!(sections.len(), 2);
        assert!(sections[1].starts_with("Processing file: "));
        assert_eq!(parse_parakeet_words(sections[0], 3_845).unwrap().len(), 17);
    }
}
