use crate::{
    persistent_app_root,
    whisper_runtime::{
        install_cuda_bundle, parakeet_cli_in_pinned_bundle, PARAKEET_MODEL_FILE,
        PARAKEET_MODEL_REVISION, PARAKEET_MODEL_SHA256,
    },
};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use storyteller_core::{fingerprint_source_file, CancellationToken};

const FFMPEG_URL: &str = "https://github.com/GyanD/codexffmpeg/releases/download/9.0.1/ffmpeg-9.0.1-essentials_build.zip";
const FFMPEG_SHA256: &str = "fec81ae03971d9dd4be3ebe02e263bd2ec1d789483f931bdba5f5715e65da2e9";

#[derive(Debug, Clone, Default)]
pub struct RuntimeStatus {
    pub whisper: crate::WhisperRuntimeStatus,
    pub workers: crate::WorkerRecommendation,
    pub ffmpeg: Option<PathBuf>,
    pub parakeet_cli: Option<PathBuf>,
    pub parakeet_model: Option<PathBuf>,
}

impl RuntimeStatus {
    pub fn ready(&self) -> bool {
        self.ffmpeg.is_some() && self.parakeet_cli.is_some() && self.parakeet_model.is_some()
    }

    pub fn ready_for(&self, backend: storyteller_core::TranscriptionBackend) -> bool {
        self.ffmpeg.is_some()
            && match backend {
                storyteller_core::TranscriptionBackend::Parakeet => self.ready(),
                storyteller_core::TranscriptionBackend::WhisperCuda => self.whisper.ready(),
            }
    }

    pub fn summary(&self) -> String {
        let mut missing = Vec::new();
        if self.ffmpeg.is_none() {
            missing.push("FFmpeg");
        }
        if self.parakeet_cli.is_none() {
            missing.push("Parakeet engine");
        }
        if self.parakeet_model.is_none() {
            missing.push("Parakeet model");
        }
        if missing.is_empty() {
            if self.whisper.nvidia_gpu_ready() {
                "Ready — Parakeet on NVIDIA GPU · 1 worker".into()
            } else {
                "Ready — Parakeet on CPU".into()
            }
        } else {
            format!("Missing: {}", missing.join(", "))
        }
    }

    pub fn summary_for(&self, backend: storyteller_core::TranscriptionBackend) -> String {
        match backend {
            storyteller_core::TranscriptionBackend::Parakeet => self.summary(),
            storyteller_core::TranscriptionBackend::WhisperCuda if self.ffmpeg.is_none() => {
                format!("Missing: FFmpeg. {}", self.whisper.summary())
            }
            storyteller_core::TranscriptionBackend::WhisperCuda => self.whisper.summary(),
        }
    }

    pub fn ffmpeg_text(&self) -> String {
        dependency_text(self.ffmpeg.as_deref())
    }
    pub fn transcription_text(&self) -> String {
        dependency_text(self.parakeet_cli.as_deref())
    }
    pub fn model_text(&self) -> String {
        dependency_text(self.parakeet_model.as_deref())
    }
}

pub fn detect_runtime() -> RuntimeStatus {
    let ffmpeg = executable_candidates("STORYTELLER_FFMPEG", "ffmpeg")
        .into_iter()
        .find(|path| probe_ffmpeg(path));
    // Parakeet runs from the pinned engine bundle, never a stray executable.
    let mut engines = Vec::new();
    if let Some(path) = nonempty_env_path("STORYTELLER_PARAKEET") {
        engines.push(path);
    }
    for root in persistent_app_root().into_iter().chain(executable_dir()) {
        engines.push(root.join("tools/whisper-cuda/parakeet-cli.exe"));
    }
    let parakeet_cli = engines
        .into_iter()
        .find(|path| parakeet_cli_in_pinned_bundle(path));
    let mut models = Vec::new();
    if let Some(path) = nonempty_env_path("STORYTELLER_PARAKEET_MODEL") {
        models.push(path);
    }
    for root in persistent_app_root().into_iter().chain(executable_dir()) {
        models.push(root.join("models").join(PARAKEET_MODEL_FILE));
    }
    RuntimeStatus {
        whisper: crate::whisper_runtime::detect_whisper_runtime(),
        workers: crate::worker_recommendation::detect_worker_recommendation(),
        ffmpeg,
        parakeet_cli,
        parakeet_model: models
            .into_iter()
            .find(|path| verified_file(path, PARAKEET_MODEL_SHA256)),
    }
}

pub fn configure_runtime_environment() -> RuntimeStatus {
    let runtime = detect_runtime();
    for (name, path) in [
        ("STORYTELLER_FFMPEG", runtime.ffmpeg.as_ref()),
        ("STORYTELLER_PARAKEET", runtime.parakeet_cli.as_ref()),
        (
            "STORYTELLER_PARAKEET_MODEL",
            runtime.parakeet_model.as_ref(),
        ),
        ("STORYTELLER_WHISPER", runtime.whisper.cli.as_ref()),
        ("STORYTELLER_WHISPER_MODEL", runtime.whisper.model.as_ref()),
    ] {
        if let Some(path) = path {
            env::set_var(name, path);
        }
    }
    runtime
}

pub fn install_missing_dependencies(
    runtime: &RuntimeStatus,
    mut progress: impl FnMut(String),
) -> Result<(), String> {
    install_ffmpeg_if_missing(runtime, &mut progress)?;
    let root = persistent_app_root().ok_or("Windows LOCALAPPDATA is unavailable.")?;
    fs::create_dir_all(root.join("tools"))
        .map_err(|error| format!("Could not create runtime folder: {error}"))?;
    fs::create_dir_all(root.join("models"))
        .map_err(|error| format!("Could not create model folder: {error}"))?;
    if runtime.parakeet_cli.is_none() {
        install_cuda_bundle(&mut progress)?;
    }
    if runtime.parakeet_model.is_none() {
        progress("Downloading and verifying Parakeet TDT 0.6B Q8 (669 MB)…".into());
        let url = format!("https://huggingface.co/ggml-org/parakeet-GGUF/resolve/{PARAKEET_MODEL_REVISION}/{PARAKEET_MODEL_FILE}");
        download_verified(
            &url,
            &root.join("models").join(PARAKEET_MODEL_FILE),
            PARAKEET_MODEL_SHA256,
        )?;
    }
    Ok(())
}

pub(crate) fn install_ffmpeg_if_missing(
    runtime: &RuntimeStatus,
    progress: &mut impl FnMut(String),
) -> Result<(), String> {
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return Err("Automatic dependency installation is supported on Windows x64.".into());
    }
    let root = persistent_app_root().ok_or("Windows LOCALAPPDATA is unavailable.")?;
    fs::create_dir_all(root.join("tools"))
        .map_err(|error| format!("Could not create runtime folder: {error}"))?;
    fs::create_dir_all(root.join("models"))
        .map_err(|error| format!("Could not create model folder: {error}"))?;
    if runtime.ffmpeg.is_none() {
        progress("Downloading and verifying FFmpeg 9.0.1…".into());
        let archive = root.join("tools/ffmpeg.download.zip");
        download_verified(FFMPEG_URL, &archive, FFMPEG_SHA256)?;
        let expanded = root.join("tools/ffmpeg.extract.tmp");
        let script = format!(
            r#"
$ErrorActionPreference = 'Stop'
$expanded = {expanded}
try {{
    if (Test-Path -LiteralPath $expanded) {{ Remove-Item -LiteralPath $expanded -Recurse -Force }}
    Expand-Archive -LiteralPath {archive} -DestinationPath $expanded
    $files = @(Get-ChildItem -LiteralPath $expanded -Recurse -Filter 'ffmpeg.exe' -File)
    if ($files.Count -ne 1) {{ throw 'FFmpeg archive has an ambiguous executable' }}
    Copy-Item -LiteralPath $files[0].FullName -Destination {destination} -Force
}} finally {{
    if (Test-Path -LiteralPath $expanded) {{ Remove-Item -LiteralPath $expanded -Recurse -Force }}
    Remove-Item -LiteralPath {archive} -Force -ErrorAction SilentlyContinue
}}
"#,
            expanded = ps_path(&expanded),
            archive = ps_path(&archive),
            destination = ps_path(&root.join("tools/ffmpeg.exe"))
        );
        run_powershell(&script)?;
        if !probe_ffmpeg(&root.join("tools/ffmpeg.exe")) {
            return Err("Downloaded FFmpeg could not be started.".into());
        }
    }
    Ok(())
}

pub(crate) fn download_verified(url: &str, destination: &Path, sha256: &str) -> Result<(), String> {
    // Download beside the destination so final publication stays on one volume.
    let temporary = destination.with_extension("download.tmp");
    // curl.exe ships with Windows 10 1803+ and streams at line speed;
    // Invoke-WebRequest buffers progress records and crawls on large files.
    match Command::new("curl.exe")
        .args([
            "--location",
            "--fail",
            "--retry",
            "3",
            "--retry-delay",
            "2",
            "--silent",
            "--show-error",
            "--output",
        ])
        .arg(&temporary)
        .arg(url)
        .status()
    {
        Ok(status) if status.success() => {}
        Ok(status) => {
            let _ = fs::remove_file(&temporary);
            return Err(format!(
                "Dependency download failed with exit code {}.",
                status.code().unwrap_or_default()
            ));
        }
        // No curl.exe on this system: fall back to the slow PowerShell path.
        Err(_) => return download_verified_with_powershell(url, destination, sha256, &temporary),
    }
    if !verified_file(&temporary, sha256) {
        let _ = fs::remove_file(&temporary);
        return Err("Dependency checksum mismatch".into());
    }
    fs::rename(&temporary, destination)
        .map_err(|error| format!("Could not publish dependency: {error}"))
}

fn download_verified_with_powershell(
    url: &str,
    destination: &Path,
    sha256: &str,
    temporary: &Path,
) -> Result<(), String> {
    let script = format!(
        r#"
$ErrorActionPreference = 'Stop'
$temporary = {temporary}
try {{
    Invoke-WebRequest -Uri {url} -OutFile $temporary
    if ((Get-FileHash -LiteralPath $temporary -Algorithm SHA256).Hash.ToLowerInvariant() -ne {sha256}) {{ throw 'Dependency checksum mismatch' }}
    Move-Item -LiteralPath $temporary -Destination {destination} -Force
}} finally {{
    if (Test-Path -LiteralPath $temporary) {{ Remove-Item -LiteralPath $temporary -Force }}
}}
"#,
        temporary = ps_path(temporary),
        url = ps_string(url),
        sha256 = ps_string(sha256),
        destination = ps_path(destination)
    );
    run_powershell(&script)
}

pub(crate) fn run_powershell(script: &str) -> Result<(), String> {
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .map_err(|error| format!("Could not start dependency installer: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(format!("Dependency installation failed: {}", stderr.trim()))
}

pub(crate) fn verified_file(path: &Path, sha256: &str) -> bool {
    fingerprint_source_file(path, &CancellationToken::default(), "Runtime asset")
        .is_ok_and(|fingerprint| fingerprint == format!("sha256:{sha256}"))
}

pub(crate) fn dependency_text(path: Option<&Path>) -> String {
    path.map(|path| format!("Ready — {}", path.display()))
        .unwrap_or_else(|| "Missing".into())
}

fn executable_candidates(variable: &str, name: &str) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = nonempty_env_path(variable) {
        candidates.push(path);
    }
    let name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.into()
    };
    if let Some(root) = persistent_app_root() {
        candidates.push(root.join("tools").join(&name));
    }
    if let Some(root) = executable_dir() {
        candidates.push(root.join("tools").join(&name));
        candidates.push(root.join(&name));
    }
    if let Some(path) = env::var_os("PATH") {
        candidates.extend(env::split_paths(&path).map(|path| path.join(&name)));
    }
    candidates
}

fn nonempty_env_path(variable: &str) -> Option<PathBuf> {
    env::var_os(variable)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}
fn executable_dir() -> Option<PathBuf> {
    env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
}
fn probe_ffmpeg(path: &Path) -> bool {
    Command::new(path)
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}
pub(crate) fn ps_string(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}
pub(crate) fn ps_path(path: &Path) -> String {
    ps_string(&path.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_runtime_assets_are_pinned_and_unverified_bytes_fail() {
        assert_eq!(PARAKEET_MODEL_SHA256.len(), 64);
        assert!(!verified_file(
            Path::new("missing.bin"),
            PARAKEET_MODEL_SHA256
        ));
        assert_eq!(ps_string("O'Brien"), "'O''Brien'");
    }

    #[test]
    fn summary_reports_only_missing_assets() {
        let runtime = RuntimeStatus {
            ffmpeg: Some("ffmpeg.exe".into()),
            ..Default::default()
        };
        assert_eq!(
            runtime.summary(),
            "Missing: Parakeet engine, Parakeet model"
        );
    }

    #[test]
    fn parakeet_summary_reports_gpu_when_one_is_ready() {
        let runtime = RuntimeStatus {
            ffmpeg: Some("ffmpeg.exe".into()),
            parakeet_cli: Some("parakeet-cli.exe".into()),
            parakeet_model: Some("model.bin".into()),
            whisper: crate::WhisperRuntimeStatus {
                gpu: Some(crate::NvidiaGpu {
                    name: "Test GPU".into(),
                    free_vram_mib: 8192,
                }),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            runtime.summary(),
            "Ready — Parakeet on NVIDIA GPU · 1 worker"
        );
    }
}
