use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{mpsc, RwLock};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::engine::DownloadEngine;
use crate::error::{LinkDropError, Result};
use crate::model::{DownloadProgress, DownloadRequest, DownloadStatus, MediaMetadata};
use crate::url_utils::validate_url;

/// Configuration for [`MockEngine`] to simulate real downloads in offline / CI tests.
#[derive(Debug, Clone)]
pub struct MockEngineConfig {
    /// Number of progress steps emitted per download (e.g., 5 -> 20%, 40%, ..., 100%).
    pub steps: u32,
    /// Artificial delay between progress steps.
    pub step_delay: Duration,
    /// Simulated total media size in bytes.
    pub total_bytes: u64,
    /// Whether to write an actual placeholder file to `request.output_dir`.
    pub create_output_file: bool,
}

impl Default for MockEngineConfig {
    fn default() -> Self {
        Self {
            steps: 5,
            step_delay: Duration::from_millis(15),
            total_bytes: 10 * 1024 * 1024,
            create_output_file: true,
        }
    }
}

/// Deterministic, offline [`DownloadEngine`] for unit and integration testing.
#[derive(Debug, Clone)]
pub struct MockEngine {
    config: MockEngineConfig,
    failing_urls: Arc<RwLock<HashSet<String>>>,
}

impl Default for MockEngine {
    fn default() -> Self {
        Self::new(MockEngineConfig::default())
    }
}

impl MockEngine {
    pub fn new(config: MockEngineConfig) -> Self {
        Self {
            config,
            failing_urls: Arc::new(RwLock::new(HashSet::new())),
        }
    }

    /// Configures a URL (or substring) to fail during metadata fetch or download.
    pub async fn fail_for(&self, pattern: impl Into<String>) {
        self.failing_urls.write().await.insert(pattern.into());
    }

    async fn should_fail(&self, url: &str) -> bool {
        let guard = self.failing_urls.read().await;
        guard.iter().any(|p| url.contains(p.as_str()))
    }

    fn slug_from_url(url: &str) -> String {
        let raw: String = url
            .chars()
            .rev()
            .take(18)
            .collect::<String>()
            .chars()
            .rev()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let trimmed = raw.trim_matches('_');
        if trimmed.is_empty() {
            "sample_media".to_string()
        } else {
            trimmed.to_string()
        }
    }
}

#[async_trait]
impl DownloadEngine for MockEngine {
    async fn fetch_metadata(&self, url: &str) -> Result<MediaMetadata> {
        let valid_url = validate_url(url)?;
        if self.should_fail(&valid_url).await {
            return Err(LinkDropError::ProcessFailed {
                code: Some(1),
                stderr: format!("mock engine forced failure for {valid_url}"),
            });
        }

        let slug = Self::slug_from_url(&valid_url);
        Ok(MediaMetadata {
            id: format!("mock-{slug}"),
            title: format!("Mock Video ({slug})"),
            uploader: Some("LinkDrop Mock Channel".to_string()),
            duration_secs: Some(215),
            thumbnail: Some(format!("https://img.example.com/{slug}.jpg")),
            webpage_url: valid_url,
            filesize_approx: Some(self.config.total_bytes),
            extractor: Some("mock".to_string()),
        })
    }

    async fn download(
        &self,
        task_id: Uuid,
        request: &DownloadRequest,
        progress_tx: mpsc::Sender<DownloadProgress>,
        cancel_token: CancellationToken,
    ) -> Result<PathBuf> {
        let valid_url = validate_url(&request.url)?;
        if self.should_fail(&valid_url).await {
            return Err(LinkDropError::ProcessFailed {
                code: Some(1),
                stderr: format!("mock download failed for {valid_url}"),
            });
        }

        tokio::fs::create_dir_all(&request.output_dir)
            .await
            .map_err(|_| LinkDropError::OutputDir(request.output_dir.clone()))?;

        let slug = Self::slug_from_url(&valid_url);
        let filename = format!("{slug}.{}", request.quality.extension());
        let output_path = request.output_dir.join(&filename);
        let steps = self.config.steps.max(1);

        for step in 1..=steps {
            tokio::select! {
                _ = cancel_token.cancelled() => {
                    return Err(LinkDropError::Cancelled(task_id));
                }
                _ = tokio::time::sleep(self.config.step_delay) => {}
            }

            let percent = (step as f32 / steps as f32) * 100.0;
            let downloaded = (self.config.total_bytes * step as u64) / steps as u64;
            let remaining_steps = (steps - step) as u64;
            let eta_secs = remaining_steps;
            let speed_bps = if self.config.step_delay.as_millis() > 0 {
                (self.config.total_bytes / steps as u64) * 1000
                    / (self.config.step_delay.as_millis() as u64).max(1)
            } else {
                5 * 1024 * 1024
            };

            let progress = DownloadProgress {
                task_id,
                percent,
                downloaded_bytes: Some(downloaded),
                total_bytes: Some(self.config.total_bytes),
                speed_bytes_per_sec: Some(speed_bps),
                speed_text: Some(format!("{}/s", crate::url_utils::format_bytes(speed_bps))),
                eta_secs: Some(eta_secs),
                eta_text: Some(crate::url_utils::format_duration(eta_secs)),
                status: if step == steps {
                    DownloadStatus::PostProcessing
                } else {
                    DownloadStatus::Downloading
                },
                filename: Some(filename.clone()),
            };

            let _ = progress_tx.send(progress).await;
        }

        if cancel_token.is_cancelled() {
            return Err(LinkDropError::Cancelled(task_id));
        }

        if self.config.create_output_file {
            tokio::fs::write(
                &output_path,
                format!("LinkDrop mock payload for {valid_url}\n"),
            )
            .await?;
        }

        Ok(output_path)
    }

    async fn version(&self) -> Result<String> {
        Ok(format!("mock-{}", env!("CARGO_PKG_VERSION")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::QualityPreset;

    #[tokio::test]
    async fn mock_engine_downloads_and_reports_progress() {
        let dir = tempfile::tempdir().unwrap();
        let engine = MockEngine::new(MockEngineConfig {
            steps: 4,
            step_delay: Duration::from_millis(5),
            total_bytes: 4000,
            create_output_file: true,
        });

        let task_id = Uuid::new_v4();
        let req = DownloadRequest::new(
            "https://example.com/watch?v=test123",
            QualityPreset::BestVideo,
            dir.path().to_path_buf(),
        );
        let (tx, mut rx) = mpsc::channel(16);
        let token = CancellationToken::new();

        let path = engine.download(task_id, &req, tx, token).await.unwrap();
        assert!(path.exists());
        assert_eq!(path.extension().and_then(|s| s.to_str()), Some("mp4"));

        let mut updates = Vec::new();
        while let Ok(p) = rx.try_recv() {
            updates.push(p);
        }
        assert_eq!(updates.len(), 4);
        assert!((updates.last().unwrap().percent - 100.0).abs() < f32::EPSILON);
    }

    #[tokio::test]
    async fn mock_engine_respects_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        let engine = MockEngine::new(MockEngineConfig {
            steps: 10,
            step_delay: Duration::from_millis(50),
            ..Default::default()
        });

        let task_id = Uuid::new_v4();
        let req = DownloadRequest::new(
            "https://example.com/watch?v=cancelme",
            QualityPreset::AudioMp3,
            dir.path().to_path_buf(),
        );
        let (tx, _rx) = mpsc::channel(16);
        let token = CancellationToken::new();
        let token_clone = token.clone();

        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(25)).await;
            token_clone.cancel();
        });

        let res = engine.download(task_id, &req, tx, token).await;
        assert!(matches!(res, Err(LinkDropError::Cancelled(id)) if id == task_id));
    }
}
