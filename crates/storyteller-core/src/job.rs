use crate::{
    AudioReviewPolicy, PipelineProgress, PipelineStage, ResumeContext, ResumePlan, StageStatus,
    ValidatedResumePlan,
};
use std::path::PathBuf;
use uuid::Uuid;

pub type JobId = Uuid;

pub const MIN_TRANSCRIPTION_WORKERS: usize = 1;
// Application safety ceiling for manual parallelism, not a Parakeet model limit.
pub const MAX_TRANSCRIPTION_WORKERS: usize = 16;

#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptionBackend {
    #[default]
    // Recovery records saved before the Parakeet replacement still say "whistle".
    #[serde(alias = "whistle")]
    Parakeet,
    WhisperCuda,
}

impl TranscriptionBackend {
    pub const fn model_name(self) -> &'static str {
        match self {
            Self::Parakeet => "parakeet-tdt-0.6b-v3-q8_0",
            Self::WhisperCuda => "large-v3-turbo-q5_0",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioCodec {
    Copy,
    Opus,
    Aac,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioBitrate {
    Kbps32,
    Kbps64,
    Kbps96,
}

impl AudioBitrate {
    pub const fn kbps(self) -> u16 {
        match self {
            Self::Kbps32 => 32,
            Self::Kbps64 => 64,
            Self::Kbps96 => 96,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AudioEncoding {
    pub codec: AudioCodec,
    pub bitrate: Option<AudioBitrate>,
}

impl AudioEncoding {
    pub fn new(codec: AudioCodec, bitrate: Option<AudioBitrate>) -> Result<Self, String> {
        match (codec, bitrate) {
            (AudioCodec::Copy, None) => Ok(Self { codec, bitrate }),
            (AudioCodec::Copy, Some(_)) => Err("Copy audio cannot specify a bitrate.".into()),
            (_, Some(_)) => Ok(Self { codec, bitrate }),
            (_, None) => Err("Encoded audio requires a bitrate.".into()),
        }
    }

    pub const fn copy() -> Self {
        Self {
            codec: AudioCodec::Copy,
            bitrate: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct JobSettings {
    pub audio: AudioEncoding,
    pub language: Option<String>,
    pub transcription_backend: TranscriptionBackend,
    pub transcription_model: String,
    /// Controls whether safe unmatched-audio cases may be resolved automatically or all are surfaced.
    pub audio_review_policy: AudioReviewPolicy,
    /// Maximum number of independent transcription chunks that may run concurrently.
    /// Each worker owns an isolated native engine process.
    pub transcription_workers: usize,
}

impl Default for JobSettings {
    fn default() -> Self {
        Self {
            audio: AudioEncoding {
                codec: AudioCodec::Opus,
                bitrate: Some(AudioBitrate::Kbps64),
            },
            language: Some(crate::PARAKEET_LANGUAGE.into()),
            transcription_backend: TranscriptionBackend::Parakeet,
            transcription_model: "parakeet-tdt-0.6b-v3-q8_0".into(),
            audio_review_policy: AudioReviewPolicy::Smart,
            transcription_workers: MIN_TRANSCRIPTION_WORKERS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobInputs {
    pub title: String,
    pub epub_path: PathBuf,
    pub audiobook_path: PathBuf,
    pub output_path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Waiting,
    Running,
    NeedsReview,
    Completed,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }

    pub const fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::NeedsReview)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobOutcome {
    Completed,
    Failed(String),
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StageCheckpoint {
    pub stage: PipelineStage,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub id: JobId,
    pub inputs: JobInputs,
    pub settings: JobSettings,
    pub status: JobStatus,
    pub progress: PipelineProgress,
    pub last_error: Option<String>,
    pub runtime_seconds: u64,
    pub(crate) checkpoints: Vec<StageCheckpoint>,
}

impl Job {
    pub fn new(inputs: JobInputs, mut settings: JobSettings) -> Result<Self, String> {
        if inputs.title.trim().is_empty() {
            return Err("Book title cannot be blank.".into());
        }
        if inputs.epub_path.as_os_str().is_empty() || inputs.audiobook_path.as_os_str().is_empty() {
            return Err("EPUB and audiobook sources are required.".into());
        }
        if inputs.output_path.as_os_str().is_empty() {
            return Err("Output path is required.".into());
        }
        if inputs.output_path == inputs.epub_path {
            return Err("Output path must not replace the source EPUB.".into());
        }
        if settings.transcription_model != settings.transcription_backend.model_name() {
            return Err("The transcription model does not match the selected backend.".into());
        }
        if settings.transcription_backend == TranscriptionBackend::WhisperCuda
            && settings.transcription_workers != 1
        {
            return Err(
                "Whisper GPU uses one worker to avoid duplicating the model in VRAM.".into(),
            );
        }
        // Older callers and recovery records used an absent/auto language. Their
        // default now means English; an explicit foreign language is never retargeted.
        let language = settings
            .language
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("auto"))
            .unwrap_or(crate::PARAKEET_LANGUAGE);
        crate::validate_parakeet_language(language)?;
        settings.language = Some(crate::PARAKEET_LANGUAGE.into());
        if !(MIN_TRANSCRIPTION_WORKERS..=MAX_TRANSCRIPTION_WORKERS)
            .contains(&settings.transcription_workers)
        {
            return Err(format!(
                "Transcription workers must be between {MIN_TRANSCRIPTION_WORKERS} and {MAX_TRANSCRIPTION_WORKERS}."
            ));
        }
        Ok(Self {
            id: Uuid::new_v4(),
            inputs,
            settings,
            status: JobStatus::Waiting,
            progress: PipelineProgress::default(),
            last_error: None,
            runtime_seconds: 0,
            checkpoints: Vec::new(),
        })
    }

    pub fn start(&mut self) -> Result<(), String> {
        if self.status != JobStatus::Waiting {
            return Err("Only waiting jobs can start.".into());
        }
        self.status = JobStatus::Running;
        Ok(())
    }

    pub fn require_review(&mut self) -> Result<(), String> {
        if self.status != JobStatus::Running {
            return Err("Only a running job can request review.".into());
        }
        self.status = JobStatus::NeedsReview;
        Ok(())
    }

    pub fn resume_after_review(&mut self) -> Result<(), String> {
        if self.status != JobStatus::NeedsReview {
            return Err("Job is not waiting for review.".into());
        }
        self.status = JobStatus::Running;
        Ok(())
    }

    pub fn finish(&mut self, outcome: JobOutcome, runtime_seconds: u64) -> Result<(), String> {
        if !self.status.is_active() {
            return Err("Only an active job can finish.".into());
        }
        self.runtime_seconds = runtime_seconds;
        match outcome {
            JobOutcome::Completed => {
                self.status = JobStatus::Completed;
                self.last_error = None;
            }
            JobOutcome::Failed(error) => {
                self.status = JobStatus::Failed;
                self.last_error = Some(error);
            }
            JobOutcome::Cancelled => {
                self.status = JobStatus::Cancelled;
                self.last_error = None;
            }
        }
        Ok(())
    }

    pub fn retry(&mut self) -> Result<(), String> {
        if !self.status.is_terminal() {
            return Err("Only a finished job can be retried.".into());
        }
        self.status = JobStatus::Waiting;
        self.last_error = None;
        if let Some(stage) = self
            .progress
            .stages()
            .iter()
            .find(|stage| stage.status == StageStatus::Failed)
            .map(|stage| stage.stage)
        {
            self.progress.reset_from(stage);
        }
        Ok(())
    }

    pub fn retry_from_scratch(&mut self) -> Result<(), String> {
        if !matches!(self.status, JobStatus::Failed | JobStatus::Cancelled) {
            return Err("Only failed or cancelled jobs can restart from the beginning.".into());
        }
        self.status = JobStatus::Waiting;
        self.progress = PipelineProgress::default();
        self.last_error = None;
        self.runtime_seconds = 0;
        self.checkpoints.clear();
        Ok(())
    }

    pub fn checkpoint_completed_stage(
        &mut self,
        stage: PipelineStage,
        context: &ResumeContext,
    ) -> Result<(), String> {
        let status = self.progress.stages()[stage.index()].status;
        if !matches!(status, StageStatus::Completed | StageStatus::Cached) {
            return Err(format!(
                "Cannot checkpoint incomplete stage {}.",
                stage.label()
            ));
        }
        let checkpoint = StageCheckpoint {
            stage,
            fingerprint: context.stage_fingerprint(stage),
        };
        self.checkpoints.retain(|saved| saved.stage != stage);
        self.checkpoints.push(checkpoint);
        self.checkpoints.sort_by_key(|saved| saved.stage.index());
        Ok(())
    }

    pub fn invalidate_stale_cache(&mut self, context: &ResumeContext) -> Result<(), String> {
        if let Some(stale) = self
            .checkpoints
            .iter()
            .find(|saved| saved.fingerprint != context.stage_fingerprint(saved.stage))
            .map(|saved| saved.stage)
        {
            self.progress.reset_from(stale);
            self.checkpoints
                .retain(|saved| saved.stage.index() < stale.index());
        }
        Ok(())
    }

    pub fn resume_plan(&self, context: &ResumeContext) -> Result<ResumePlan, String> {
        let mut reusable = Vec::new();
        for stage in PipelineStage::ALL {
            let Some(saved) = self.checkpoints.iter().find(|saved| saved.stage == stage) else {
                break;
            };
            if saved.fingerprint != context.stage_fingerprint(stage) {
                break;
            }
            reusable.push(stage);
        }
        Ok(ResumePlan::new(reusable))
    }

    pub fn apply_validated_resume_plan(
        &mut self,
        plan: &ValidatedResumePlan,
    ) -> Result<(), String> {
        self.progress.reset_from(PipelineStage::Prepare);
        self.checkpoints
            .retain(|saved| plan.reusable().contains(&saved.stage));
        for stage in plan.reusable() {
            self.progress.mark_cached(*stage, None)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> JobInputs {
        JobInputs {
            title: "Test".into(),
            epub_path: "test.epub".into(),
            audiobook_path: "test.m4b".into(),
            output_path: "test (readaloud).epub".into(),
        }
    }

    fn context() -> ResumeContext {
        ResumeContext {
            epub_source: "epub:one".into(),
            audiobook_source: "audio:one".into(),
            transcription_backend: "parakeet:one".into(),
            alignment_backend: "align:one".into(),
            audio_backend: "audio:one".into(),
            ocr_backend: "ocr:one".into(),
            epub_backend: "epub:one".into(),
            effective_language: crate::PARAKEET_LANGUAGE.into(),
            effective_transcription_model: "model:one".into(),
            settings: JobSettings::default(),
        }
    }

    #[test]
    fn legacy_default_language_is_normalized_to_english() {
        for language in [None, Some(""), Some(" auto "), Some(" EN ")] {
            let settings = JobSettings {
                language: language.map(str::to_string),
                ..JobSettings::default()
            };
            let job = Job::new(inputs(), settings).unwrap();
            assert_eq!(job.settings.language.as_deref(), Some("en"));
        }
    }

    #[test]
    fn whisper_backend_requires_its_model_and_one_gpu_worker() {
        let backend = TranscriptionBackend::WhisperCuda;
        let settings = JobSettings {
            transcription_backend: backend,
            transcription_model: backend.model_name().into(),
            ..Default::default()
        };
        let job = Job::new(inputs(), settings.clone()).unwrap();
        assert_eq!(job.settings.transcription_backend, backend);
        assert_eq!(job.settings.language.as_deref(), Some("en"));
        for workers in [0, 2, 4, 16] {
            assert!(Job::new(
                inputs(),
                JobSettings {
                    transcription_workers: workers,
                    ..settings.clone()
                }
            )
            .unwrap_err()
            .contains("one worker"));
        }
        assert!(Job::new(
            inputs(),
            JobSettings {
                transcription_model: "parakeet-tdt-0.6b-v3-q8_0".into(),
                ..settings
            }
        )
        .is_err());
    }

    #[test]
    fn explicit_foreign_languages_are_rejected() {
        for language in ["de", "fr", "es", "it", "nl", "pl"] {
            let settings = JobSettings {
                language: Some(language.into()),
                ..JobSettings::default()
            };
            assert!(Job::new(inputs(), settings)
                .unwrap_err()
                .contains("English-only"));
        }
    }

    #[test]
    fn transcription_worker_count_is_bounded_for_queued_jobs() {
        let settings = JobSettings {
            transcription_workers: MAX_TRANSCRIPTION_WORKERS,
            ..JobSettings::default()
        };
        assert!(Job::new(inputs(), settings).is_ok());

        let invalid = JobSettings {
            transcription_workers: MAX_TRANSCRIPTION_WORKERS + 1,
            ..JobSettings::default()
        };
        assert!(Job::new(inputs(), invalid).is_err());
        let automatic_sentinel = JobSettings {
            transcription_workers: 0,
            ..JobSettings::default()
        };
        assert!(Job::new(inputs(), automatic_sentinel).is_err());
    }

    #[test]
    fn applying_validated_resume_plan_drops_downstream_checkpoints() {
        let mut job = Job::new(inputs(), JobSettings::default()).unwrap();
        let context = context();
        for stage in [PipelineStage::Prepare, PipelineStage::Analyze] {
            job.progress.start_stage(stage, "test").unwrap();
            job.progress.complete_stage(stage, 1).unwrap();
            job.checkpoint_completed_stage(stage, &context).unwrap();
        }

        let validated = ValidatedResumePlan::new(
            vec![PipelineStage::Prepare],
            Some(crate::InvalidResumeStage {
                stage: PipelineStage::Analyze,
                reason: "missing artifact".into(),
            }),
        );
        job.apply_validated_resume_plan(&validated).unwrap();

        assert_eq!(
            job.resume_plan(&context).unwrap().reusable(),
            &[PipelineStage::Prepare]
        );
        assert_eq!(job.checkpoints.len(), 1);
        assert_eq!(job.checkpoints[0].stage, PipelineStage::Prepare);
    }
}
