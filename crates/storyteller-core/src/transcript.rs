use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

// Leave headroom for silence-aware boundary refinement under Parakeet's 25 s input cap.
pub const DEFAULT_MAX_TRANSCRIPTION_CHUNK_MS: u64 = 25_000;
pub const CHAPTER_BOUNDARY_TOLERANCE_MS: u64 = 2_500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transcript {
    pub language: Option<String>,
    pub segments: Vec<TranscriptSegment>,
}

impl Transcript {
    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }

    pub fn duration_ms(&self) -> u64 {
        self.segments
            .iter()
            .map(|segment| segment.end_ms)
            .max()
            .unwrap_or(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptionChunk {
    pub index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
}

impl TranscriptionChunk {
    pub fn duration_ms(self) -> u64 {
        self.end_ms.saturating_sub(self.start_ms)
    }
}

pub fn read_transcript(path: &Path) -> Result<Transcript, String> {
    let data = fs::read(path)
        .map_err(|error| format!("Could not read transcript {}: {error}", path.display()))?;
    let transcript = serde_json::from_slice(&data).map_err(|error| {
        format!(
            "Could not parse normalized transcript {}: {error}",
            path.display()
        )
    })?;
    validate_transcript(&transcript, true)?;
    Ok(transcript)
}

pub fn write_transcript(path: &Path, transcript: &Transcript) -> Result<(), String> {
    validate_transcript(transcript, true)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            format!(
                "Could not create transcript directory {}: {error}",
                parent.display()
            )
        })?;
    }
    let json = serde_json::to_vec_pretty(transcript)
        .map_err(|error| format!("Could not serialize merged transcript: {error}"))?;
    fs::write(path, json).map_err(|error| {
        format!(
            "Could not write merged transcript {}: {error}",
            path.display()
        )
    })
}

pub fn plan_transcription_chunks(
    duration_ms: u64,
    chapter_boundaries_ms: &[u64],
    max_chunk_ms: u64,
) -> Result<Vec<TranscriptionChunk>, String> {
    plan_transcription_chunks_with_limit(
        duration_ms,
        chapter_boundaries_ms,
        max_chunk_ms,
        crate::PARAKEET_MAX_CHUNK_MS,
    )
}

pub(crate) fn plan_transcription_chunks_with_limit(
    duration_ms: u64,
    chapter_boundaries_ms: &[u64],
    max_chunk_ms: u64,
    max_allowed_ms: u64,
) -> Result<Vec<TranscriptionChunk>, String> {
    if duration_ms == 0 {
        return Err("Audiobook duration must be positive before transcription chunking.".into());
    }
    if max_chunk_ms == 0 || max_chunk_ms > max_allowed_ms {
        return Err("Transcription chunk target exceeds its backend limit.".into());
    }

    let tolerance_ms = CHAPTER_BOUNDARY_TOLERANCE_MS.min(max_chunk_ms / 2);
    let mut chapters = chapter_boundaries_ms
        .iter()
        .copied()
        .filter(|boundary| *boundary > 0 && *boundary < duration_ms)
        .collect::<Vec<_>>();
    chapters.sort_unstable();
    chapters.dedup();

    let mut chunks = Vec::new();
    let mut start_ms = 0u64;
    while start_ms < duration_ms {
        let remaining = duration_ms - start_ms;
        let end_ms = if remaining <= max_chunk_ms {
            duration_ms
        } else {
            let target = start_ms.saturating_add(max_chunk_ms).min(duration_ms);
            let lower = target.saturating_sub(tolerance_ms).max(start_ms + 1);
            let upper = target.min(duration_ms - 1);
            chapters
                .iter()
                .copied()
                .filter(|boundary| *boundary >= lower && *boundary <= upper)
                .min_by_key(|boundary| boundary.abs_diff(target))
                .unwrap_or(target)
        };
        if end_ms <= start_ms {
            return Err("Transcription chunk planner produced a non-positive range.".into());
        }
        chunks.push(TranscriptionChunk {
            index: chunks.len(),
            start_ms,
            end_ms,
        });
        start_ms = end_ms;
    }
    validate_chunk_plan_with_limit(duration_ms, &chunks, max_allowed_ms)?;
    Ok(chunks)
}

pub fn validate_chunk_plan(duration_ms: u64, chunks: &[TranscriptionChunk]) -> Result<(), String> {
    validate_chunk_plan_with_limit(duration_ms, chunks, crate::PARAKEET_MAX_CHUNK_MS)
}

pub(crate) fn validate_chunk_plan_with_limit(
    duration_ms: u64,
    chunks: &[TranscriptionChunk],
    max_allowed_ms: u64,
) -> Result<(), String> {
    if chunks.is_empty() {
        return Err("Transcription chunk plan is empty.".into());
    }
    if chunks[0].start_ms != 0 {
        return Err(
            "Transcription chunk plan does not begin at the start of the audiobook.".into(),
        );
    }
    let mut previous_end = 0u64;
    for (position, chunk) in chunks.iter().enumerate() {
        if chunk.index != position {
            return Err("Transcription chunk indices are not contiguous.".into());
        }
        if chunk.start_ms != previous_end || chunk.end_ms <= chunk.start_ms {
            return Err("Transcription chunks must form one continuous positive timeline.".into());
        }
        if chunk.duration_ms() > max_allowed_ms {
            return Err("Transcription ownership range exceeds its backend limit.".into());
        }
        if chunk.end_ms > duration_ms {
            return Err("Transcription chunk extends beyond the audiobook duration.".into());
        }
        previous_end = chunk.end_ms;
    }
    if previous_end != duration_ms {
        return Err("Transcription chunk plan does not cover the complete audiobook.".into());
    }
    Ok(())
}

pub fn merge_chunk_transcripts(
    duration_ms: u64,
    parts: &[(TranscriptionChunk, Transcript)],
) -> Result<Transcript, String> {
    let chunks = parts.iter().map(|(chunk, _)| *chunk).collect::<Vec<_>>();
    validate_chunk_plan(duration_ms, &chunks)?;

    let mut language = None::<String>;
    let mut segments = Vec::new();
    let mut previous_end_ms = 0u64;
    for (chunk, transcript) in parts {
        validate_transcript(transcript, false)?;
        if language.is_none() {
            language = transcript.language.clone();
        }
        let chunk_duration = chunk.duration_ms();
        for segment in &transcript.segments {
            if segment.end_ms > chunk_duration {
                return Err(format!(
                    "chunk {} contains a segment ending at {} ms beyond its {} ms duration.",
                    chunk.index + 1,
                    segment.end_ms,
                    chunk_duration
                ));
            }
            let start_ms = chunk
                .start_ms
                .checked_add(segment.start_ms)
                .ok_or("Merged segment start overflowed.")?;
            let end_ms = chunk
                .start_ms
                .checked_add(segment.end_ms)
                .ok_or("Merged segment end overflowed.")?;
            if !segments.is_empty() && start_ms < previous_end_ms {
                return Err(format!(
                    "Merged chunk {} overlaps the previous transcript at {} ms.",
                    chunk.index + 1,
                    start_ms
                ));
            }
            previous_end_ms = end_ms;
            segments.push(TranscriptSegment {
                start_ms,
                end_ms,
                text: segment.text.clone(),
            });
        }
    }

    let merged = Transcript { language, segments };
    validate_transcript(&merged, true)?;
    Ok(merged)
}

pub(crate) fn validate_transcript(
    transcript: &Transcript,
    require_nonempty: bool,
) -> Result<(), String> {
    let mut previous_end_ms = 0u64;
    let mut seen = 0usize;
    for (index, segment) in transcript.segments.iter().enumerate() {
        if segment.text.trim().is_empty() {
            return Err(format!("segment {} has blank text.", index + 1));
        }
        if segment.end_ms <= segment.start_ms {
            return Err(format!(
                "segment {} has a non-positive duration ({}..{} ms).",
                index + 1,
                segment.start_ms,
                segment.end_ms
            ));
        }
        if seen > 0 && segment.start_ms < previous_end_ms {
            return Err(format!(
                "segment {} overlaps or moves backward in time ({} ms starts before the previous end at {} ms).",
                index + 1,
                segment.start_ms,
                previous_end_ms
            ));
        }
        previous_end_ms = segment.end_ms;
        seen += 1;
    }
    if require_nonempty && seen == 0 {
        return Err("transcript contains no timed text segments.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_zero_duration_and_overlapping_segments() {
        let zero = Transcript {
            language: None,
            segments: vec![TranscriptSegment {
                start_ms: 100,
                end_ms: 100,
                text: "Zero duration".into(),
            }],
        };
        assert!(validate_transcript(&zero, true).is_err());

        let overlap = Transcript {
            language: None,
            segments: vec![
                TranscriptSegment {
                    start_ms: 0,
                    end_ms: 1000,
                    text: "First".into(),
                },
                TranscriptSegment {
                    start_ms: 900,
                    end_ms: 1500,
                    text: "Second".into(),
                },
            ],
        };
        assert!(validate_transcript(&overlap, true).is_err());
    }

    #[test]
    fn chapter_preference_never_exceeds_the_model_limit() {
        let chunks = plan_transcription_chunks(60_001, &[18_000, 38_000], 20_000).unwrap();
        assert_eq!(chunks[0].end_ms, 18_000);
        assert_eq!(chunks[1].end_ms, 38_000);
        assert_eq!(chunks.last().unwrap().end_ms, 60_001);
        assert!(chunks.iter().all(|chunk| chunk.duration_ms() <= 20_000));
    }

    #[test]
    fn covers_a_long_book_including_the_final_millisecond() {
        for duration in [1, 19_999, 20_000, 20_001, 36_000_001] {
            let chunks = plan_transcription_chunks(duration, &[], 20_000).unwrap();
            validate_chunk_plan(duration, &chunks).unwrap();
            assert_eq!(chunks.last().unwrap().end_ms, duration);
            assert!(chunks.iter().all(|chunk| chunk.duration_ms() <= 20_000));
        }
        assert!(plan_transcription_chunks(40_000, &[], 25_001).is_err());
    }

    #[test]
    fn merges_local_chunk_timestamps_into_global_timeline() {
        let chunks = plan_transcription_chunks(40_000, &[], 20_000).unwrap();
        let parts = vec![
            (
                chunks[0],
                Transcript {
                    language: Some("en".into()),
                    segments: vec![TranscriptSegment {
                        start_ms: 1_000,
                        end_ms: 10_000,
                        text: "First".into(),
                    }],
                },
            ),
            (
                chunks[1],
                Transcript {
                    language: Some("en".into()),
                    segments: vec![TranscriptSegment {
                        start_ms: 2_000,
                        end_ms: 8_000,
                        text: "Second".into(),
                    }],
                },
            ),
        ];
        let merged = merge_chunk_transcripts(40_000, &parts).unwrap();
        assert_eq!(merged.segments[0].start_ms, 1_000);
        assert_eq!(merged.segments[1].start_ms, 22_000);
        assert_eq!(merged.segments[1].end_ms, 28_000);
    }

    #[test]
    fn merge_allows_a_silent_chunk_but_not_an_empty_final_transcript() {
        let chunks = plan_transcription_chunks(40_000, &[], 20_000).unwrap();
        let parts = vec![
            (
                chunks[0],
                Transcript {
                    language: Some("en".into()),
                    segments: Vec::new(),
                },
            ),
            (
                chunks[1],
                Transcript {
                    language: Some("en".into()),
                    segments: vec![TranscriptSegment {
                        start_ms: 1_000,
                        end_ms: 2_000,
                        text: "Speech".into(),
                    }],
                },
            ),
        ];
        assert!(merge_chunk_transcripts(40_000, &parts).is_ok());

        let all_silent = vec![
            (
                chunks[0],
                Transcript {
                    language: None,
                    segments: Vec::new(),
                },
            ),
            (
                chunks[1],
                Transcript {
                    language: None,
                    segments: Vec::new(),
                },
            ),
        ];
        assert!(merge_chunk_transcripts(40_000, &all_silent).is_err());
    }
}
