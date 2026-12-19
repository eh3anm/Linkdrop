use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::LinkDropError;

/// Quality / format preset for media downloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum QualityPreset {
    /// Highest available video + audio merged into an MP4/MKV container.
    #[default]
    BestVideo,
    /// Up to 1080p video + best audio.
    Video1080p,
    /// Up to 720p video + best audio.
    Video720p,
    /// Audio-only extracted as MP3.
    AudioMp3,
    /// Audio-only extracted as M4A.
    AudioM4a,
}

impl QualityPreset {
    /// Returns `true` if this preset downloads audio only.
    pub fn is_audio_only(&self) -> bool {
        matches!(self, Self::AudioMp3 | Self::AudioM4a)
    }

    /// Returns a human-readable label for UI display.
    pub fn label(&self) -> &'static str {
        match self {
            Self::BestVideo => "Best Video",
            Self::Video1080p => "1080p",
            Self::Video720p => "720p",
            Self::AudioMp3 => "Audio (MP3)",
            Self::AudioM4a => "Audio (M4A)",
        }
    }

    /// Returns all presets in UI display order.
    pub fn all() -> &'static [QualityPreset] {
        &[
            Self::BestVideo,
            Self::Video1080p,
            Self::Video720p,
            Self::AudioMp3,
            Self::AudioM4a,
        ]
    }

    /// Cycles to the next quality preset.
    pub fn next(&self) -> Self {
        match self {
            Self::BestVideo => Self::Video1080p,
            Self::Video1080p => Self::Video720p,
            Self::Video720p => Self::AudioMp3,
            Self::AudioMp3 => Self::AudioM4a,
            Self::AudioM4a => Self::BestVideo,
        }
    }

    /// Returns the `yt-dlp` CLI arguments corresponding to this preset.
    pub fn yt_dlp_args(&self) -> Vec<&'static str> {
        match self {
            Self::BestVideo => vec![
                "-f",
                "bestvideo[ext=mp4]+bestaudio[ext=m4a]/bestvideo+bestaudio/best",
                "--merge-output-format",
                "mp4",
            ],
            Self::Video1080p => vec![
                "-f",
                "bestvideo[height<=1080][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=1080]+bestaudio/best[height<=1080]",
                "--merge-output-format",
                "mp4",
            ],
            Self::Video720p => vec![
                "-f",
                "bestvideo[height<=720][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=720]+bestaudio/best[height<=720]",
                "--merge-output-format",
                "mp4",
            ],
            Self::AudioMp3 => vec![
                "-f",
                "bestaudio/best",
                "-x",
                "--audio-format",
                "mp3",
                "--audio-quality",
                "0",
            ],
            Self::AudioM4a => vec![
                "-f",
                "bestaudio/best",
                "-x",
                "--audio-format",
                "m4a",
                "--audio-quality",
                "0",
            ],
        }
    }

    /// Preferred file extension produced by this preset.
    pub fn extension(&self) -> &'static str {
        match self {
            Self::BestVideo | Self::Video1080p | Self::Video720p => "mp4",
            Self::AudioMp3 => "mp3",
            Self::AudioM4a => "m4a",
        }
    }
}

impl fmt::Display for QualityPreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl FromStr for QualityPreset {
    type Err = LinkDropError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "best" | "best_video" | "bestvideo" | "max" | "4k" => Ok(Self::BestVideo),
            "1080" | "1080p" | "video_1080p" | "fhd" => Ok(Self::Video1080p),
            "720" | "720p" | "video_720p" | "hd" => Ok(Self::Video720p),
            "mp3" | "audio" | "audio_mp3" => Ok(Self::AudioMp3),
            "m4a" | "aac" | "audio_m4a" => Ok(Self::AudioM4a),
            other => Err(LinkDropError::InvalidQuality(other.to_string())),
        }
    }
}

/// Metadata extracted from a media URL (e.g., via `yt-dlp --dump-json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaMetadata {
    pub id: String,
    pub title: String,
    pub uploader: Option<String>,
    pub duration_secs: Option<u64>,
    pub thumbnail: Option<String>,
    pub webpage_url: String,
    pub filesize_approx: Option<u64>,
    pub extractor: Option<String>,
}

/// Lifecycle state of a download task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
pub enum DownloadStatus {
    Queued,
    FetchingMetadata,
    Downloading,
    PostProcessing,
    Paused,
    Completed,
    Failed(String),
    Cancelled,
}

impl DownloadStatus {
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Completed | Self::Failed(_) | Self::Cancelled)
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self,
            Self::FetchingMetadata | Self::Downloading | Self::PostProcessing
        )
    }
}

impl fmt::Display for DownloadStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Queued => f.write_str("Queued"),
            Self::FetchingMetadata => f.write_str("Fetching info"),
            Self::Downloading => f.write_str("Downloading"),
            Self::PostProcessing => f.write_str("Processing"),
            Self::Paused => f.write_str("Paused"),
            Self::Completed => f.write_str("Completed"),
            Self::Failed(err) => write!(f, "Failed: {err}"),
            Self::Cancelled => f.write_str("Cancelled"),
        }
    }
}

/// Live progress snapshot emitted during a download.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub task_id: Uuid,
    /// Percentage in `0.0..=100.0`.
    pub percent: f32,
    pub downloaded_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub speed_bytes_per_sec: Option<u64>,
    pub speed_text: Option<String>,
    pub eta_secs: Option<u64>,
    pub eta_text: Option<String>,
    pub status: DownloadStatus,
    pub filename: Option<String>,
}

impl DownloadProgress {
    pub fn queued(task_id: Uuid) -> Self {
        Self {
            task_id,
            percent: 0.0,
            downloaded_bytes: None,
            total_bytes: None,
            speed_bytes_per_sec: None,
            speed_text: None,
            eta_secs: None,
            eta_text: None,
            status: DownloadStatus::Queued,
            filename: None,
        }
    }
}

/// Parameters describing a user download request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadRequest {
    pub url: String,
    pub quality: QualityPreset,
    pub output_dir: PathBuf,
    /// Optional `yt-dlp` output template (defaults to `%(title)s.%(ext)s`).
    pub filename_template: Option<String>,
}

impl DownloadRequest {
    pub fn new(url: impl Into<String>, quality: QualityPreset, output_dir: PathBuf) -> Self {
        Self {
            url: url.into(),
            quality,
            output_dir,
            filename_template: None,
        }
    }

    pub fn with_filename_template(mut self, template: impl Into<String>) -> Self {
        self.filename_template = Some(template.into());
        self
    }

    pub fn effective_template(&self) -> &str {
        self.filename_template
            .as_deref()
            .unwrap_or("%(title)s.%(ext)s")
    }
}

/// Immutable snapshot of a task managed by [`crate::QueueManager`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskSnapshot {
    pub id: Uuid,
    pub request: DownloadRequest,
    pub metadata: Option<MediaMetadata>,
    pub progress: DownloadProgress,
    pub output_path: Option<PathBuf>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Real-time events broadcast by [`crate::QueueManager`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum QueueEvent {
    TaskAdded {
        task: Box<TaskSnapshot>,
    },
    MetadataFetched {
        task_id: Uuid,
        metadata: MediaMetadata,
    },
    ProgressUpdated {
        progress: DownloadProgress,
    },
    TaskStatusChanged {
        task_id: Uuid,
        status: DownloadStatus,
    },
    TaskCompleted {
        task_id: Uuid,
        output_path: PathBuf,
    },
    TaskFailed {
        task_id: Uuid,
        error: String,
    },
    TaskCancelled {
        task_id: Uuid,
    },
    TaskRemoved {
        task_id: Uuid,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_preset_parsing() {
        assert_eq!(
            "best".parse::<QualityPreset>().unwrap(),
            QualityPreset::BestVideo
        );
        assert_eq!(
            "1080p".parse::<QualityPreset>().unwrap(),
            QualityPreset::Video1080p
        );
        assert_eq!(
            "720p".parse::<QualityPreset>().unwrap(),
            QualityPreset::Video720p
        );
        assert_eq!(
            "mp3".parse::<QualityPreset>().unwrap(),
            QualityPreset::AudioMp3
        );
        assert_eq!(
            "m4a".parse::<QualityPreset>().unwrap(),
            QualityPreset::AudioM4a
        );
        assert!("480p".parse::<QualityPreset>().is_err());
    }

    #[test]
    fn quality_preset_cycle() {
        let mut q = QualityPreset::BestVideo;
        for _ in 0..QualityPreset::all().len() {
            q = q.next();
        }
        assert_eq!(q, QualityPreset::BestVideo);
    }
}
