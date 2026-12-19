use std::path::PathBuf;

use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::error::Result;
use crate::model::{DownloadProgress, DownloadRequest, MediaMetadata};

/// Abstraction over a media download backend (`yt-dlp` or [`crate::MockEngine`]).
#[async_trait]
pub trait DownloadEngine: Send + Sync {
    /// Fetches metadata for a media URL without downloading the media payload.
    async fn fetch_metadata(&self, url: &str) -> Result<MediaMetadata>;

    /// Executes a download, emitting [`DownloadProgress`] snapshots through `progress_tx`
    /// and honoring cooperative cancellation via `cancel_token`.
    ///
    /// Returns the final downloaded file path on success.
    async fn download(
        &self,
        task_id: Uuid,
        request: &DownloadRequest,
        progress_tx: mpsc::Sender<DownloadProgress>,
        cancel_token: CancellationToken,
    ) -> Result<PathBuf>;

    /// Returns the underlying engine version string (e.g., `2026.12.01` or `mock-0.1.0`).
    async fn version(&self) -> Result<String>;
}
