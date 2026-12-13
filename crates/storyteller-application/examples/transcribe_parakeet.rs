//! Runs the same chunked Parakeet adapter used by the desktop pipeline.
use std::{env, fs, path::PathBuf};
use storyteller_application::{
    detect_runtime, transcribe_audiobook_in_chunks, ChunkedTranscriptionConfig, TranscriptionEngine,
};
use storyteller_core::CancellationToken;

fn main() -> Result<(), String> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    if !(5..=6).contains(&args.len()) {
        return Err("Usage: transcribe_parakeet AUDIO OUTPUT_DIRECTORY FFMPEG PARAKEET_CLI PARAKEET_MODEL [WORKERS|auto]".into());
    }
    let source = PathBuf::from(&args[0]);
    let output = PathBuf::from(&args[1]);
    fs::create_dir_all(&output).map_err(|error| error.to_string())?;
    env::set_var("STORYTELLER_FFMPEG", &args[2]);
    env::set_var("STORYTELLER_PARAKEET", &args[3]);
    env::set_var("STORYTELLER_PARAKEET_MODEL", &args[4]);
    let runtime = detect_runtime();
    if !runtime.ready() {
        return Err(format!(
            "The application could not verify the supplied runtime: {}",
            runtime.summary()
        ));
    }
    let mut config = ChunkedTranscriptionConfig {
        ffmpeg: PathBuf::from(&args[2]),
        // Same auto-GPU rule as the desktop pipeline.
        engine: TranscriptionEngine::Parakeet {
            executable: PathBuf::from(&args[3]),
            model: PathBuf::from(&args[4]),
            gpu: runtime.whisper.nvidia_gpu_ready(),
        },
        workers: 1,
    };
    eprintln!("{}", runtime.workers.description());
    config.workers = match args.get(5).map(|value| value.to_string_lossy()) {
        None => runtime.workers.recommended_workers,
        Some(value) if value.eq_ignore_ascii_case("auto") => runtime.workers.recommended_workers,
        Some(value) => value.parse::<usize>().map_err(|error| error.to_string())?,
    };
    let summary = transcribe_audiobook_in_chunks(
        &source,
        &output,
        &output.join("transcript.json"),
        &config,
        &CancellationToken::default(),
        &mut |progress| {
            eprintln!(
                "{}% — {}/{} chunks",
                progress.percent, progress.completed_chunks, progress.total_chunks
            );
            Ok(())
        },
    )?;
    println!(
        "Transcribed {} ms in {} chunks with {} workers.",
        summary.duration_ms, summary.chunks, summary.effective_workers
    );
    Ok(())
}
