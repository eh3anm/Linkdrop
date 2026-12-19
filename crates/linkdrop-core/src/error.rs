use std::path::PathBuf;
use thiserror::Error;
use uuid::Uuid;

/// Unified error type for `linkdrop-core`.
#[derive(Debug, Error)]
pub enum LinkDropError {
    #[error("invalid URL: {0}")]
    InvalidUrl(String),

    #[error("invalid quality preset '{0}' (expected: best, 1080p, 720p, mp3, m4a)")]
    InvalidQuality(String),

    #[error("engine binary '{binary}' not found in local bin directory or PATH")]
    EngineNotFound { binary: String },

    #[error("bootstrap failed: {0}")]
    BootstrapFailed(String),

    #[error("unsupported platform: {os}/{arch}")]
    UnsupportedPlatform { os: String, arch: String },

    #[error("external process failed (exit code {code:?}): {stderr}")]
    ProcessFailed { code: Option<i32>, stderr: String },

    #[error("failed to parse media metadata: {0}")]
    MetadataParse(String),

    #[error("download task {0} was cancelled")]
    Cancelled(Uuid),

    #[error("download task {0} was paused")]
    Paused(Uuid),

    #[error("download task {0} not found")]
    TaskNotFound(Uuid),

    #[error("invalid state transition for task {task_id}: {reason}")]
    InvalidState { task_id: Uuid, reason: String },

    #[error("output directory does not exist or could not be created: {0}")]
    OutputDir(PathBuf),

    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, LinkDropError>;
