use std::path::PathBuf;
use std::process::Stdio;

use async_trait::async_trait;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{debug, trace};
use uuid::Uuid;

use crate::bootstrap::{probe_yt_dlp_version, EngineManager};
use crate::engine::DownloadEngine;
use crate::error::{LinkDropError, Result};
use crate::model::{DownloadProgress, DownloadRequest, DownloadStatus, MediaMetadata};
use crate::parser::{
    parse_yt_dlp_line, parse_yt_dlp_metadata, ParsedLine, YT_DLP_DOWNLOAD_TEMPLATE,
    YT_DLP_FINAL_FILE_PRINT, YT_DLP_POSTPROCESS_TEMPLATE,
};
use crate::url_utils::validate_url;

/// Real [`DownloadEngine`] powered by spawning `yt-dlp` (and optional `ffmpeg`) child processes.
#[derive(Debug, Clone)]
pub struct YtDlpEngine {
    yt_dlp_path: PathBuf,
    ffmpeg_path: Option<PathBuf>,
}

impl YtDlpEngine {
    /// Creates a [`YtDlpEngine`] pointing to explicit binary paths.
    pub fn new(yt_dlp_path: PathBuf, ffmpeg_path: Option<PathBuf>) -> Self {
        Self {
            yt_dlp_path,
            ffmpeg_path,
        }
    }

    /// Creates a [`YtDlpEngine`] from an existing `yt-dlp` binary discovered by [`EngineManager`].
    pub fn from_manager(manager: &EngineManager) -> Result<Self> {
        let yt_dlp = manager
            .resolve_yt_dlp()
            .ok_or_else(|| LinkDropError::EngineNotFound {
                binary: "yt-dlp".to_string(),
            })?;
        let ffmpeg = manager.resolve_ffmpeg().map(|b| b.path);
        Ok(Self::new(yt_dlp.path, ffmpeg))
    }

    /// Ensures `yt-dlp` is available (auto-downloading from GitHub Releases if missing) and returns
    /// a ready-to-use [`YtDlpEngine`].
    pub async fn auto_bootstrap(manager: &EngineManager) -> Result<Self> {
        let yt_dlp = manager.ensure_yt_dlp().await?;
        let ffmpeg = manager.resolve_ffmpeg().map(|b| b.path);
        Ok(Self::new(yt_dlp.path, ffmpeg))
    }

    /// Path to the configured `yt-dlp` binary.
    pub fn yt_dlp_path(&self) -> &PathBuf {
        &self.yt_dlp_path
    }

    /// Optional path to the configured `ffmpeg` binary.
    pub fn ffmpeg_path(&self) -> Option<&PathBuf> {
        self.ffmpeg_path.as_ref()
    }

    /// Builds the full argument vector for downloading a [`DownloadRequest`].
    pub fn build_download_args(&self, request: &DownloadRequest) -> Vec<String> {
        let mut args = vec![
            "--newline".to_string(),
            "--no-color".to_string(),
            "--no-playlist".to_string(),
            "--continue".to_string(),
            "--progress".to_string(),
            "--progress-template".to_string(),
            YT_DLP_DOWNLOAD_TEMPLATE.to_string(),
            "--progress-template".to_string(),
            YT_DLP_POSTPROCESS_TEMPLATE.to_string(),
            "--print".to_string(),
            YT_DLP_FINAL_FILE_PRINT.to_string(),
        ];

        for arg in request.quality.yt_dlp_args() {
            args.push(arg.to_string());
        }

        if let Some(ffmpeg) = &self.ffmpeg_path {
            if let Some(parent) = ffmpeg.parent() {
                args.push("--ffmpeg-location".to_string());
                args.push(parent.to_string_lossy().to_string());
            }
        }

        args.push("-P".to_string());
        args.push(request.output_dir.to_string_lossy().to_string());
        args.push("-o".to_string());
        args.push(request.effective_template().to_string());
        args.push("--".to_string());
        args.push(request.url.clone());

        args
    }
}

#[async_trait]
impl DownloadEngine for YtDlpEngine {
    async fn fetch_metadata(&self, url: &str) -> Result<MediaMetadata> {
        let valid_url = validate_url(url)?;
        debug!(
            "Fetching metadata with {}: {valid_url}",
            self.yt_dlp_path.display()
        );

        let output = Command::new(&self.yt_dlp_path)
            .args([
                "--dump-json",
                "--no-playlist",
                "--no-warnings",
                "--skip-download",
                "--",
                &valid_url,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(LinkDropError::ProcessFailed {
                code: output.status.code(),
                stderr: if stderr.is_empty() {
                    "yt-dlp failed to fetch metadata".to_string()
                } else {
                    stderr
                },
            });
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_yt_dlp_metadata(&stdout)
    }

    async fn download(
        &self,
        task_id: Uuid,
        request: &DownloadRequest,
        progress_tx: mpsc::Sender<DownloadProgress>,
        cancel_token: CancellationToken,
    ) -> Result<PathBuf> {
        let _ = validate_url(&request.url)?;
        tokio::fs::create_dir_all(&request.output_dir)
            .await
            .map_err(|_| LinkDropError::OutputDir(request.output_dir.clone()))?;

        let args = self.build_download_args(request);
        debug!("Spawning {} {:?}", self.yt_dlp_path.display(), args);

        let mut child = Command::new(&self.yt_dlp_path)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| LinkDropError::Io(std::io::Error::other("missing child stdout")))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| LinkDropError::Io(std::io::Error::other("missing child stderr")))?;

        let stderr_handle = tokio::spawn(async move {
            let mut reader = BufReader::new(stderr).lines();
            let mut lines = Vec::new();
            while let Ok(Some(line)) = reader.next_line().await {
                trace!("yt-dlp stderr: {line}");
                if lines.len() < 40 {
                    lines.push(line);
                }
            }
            lines.join("\n")
        });

        let stdout_progress_tx = progress_tx.clone();
        let stdout_handle = tokio::spawn(async move {
            let mut reader = BufReader::new(stdout).lines();
            let mut final_file: Option<PathBuf> = None;
            let mut last_destination: Option<PathBuf> = None;
            let mut last_progress = DownloadProgress::queued(task_id);

            while let Ok(Some(line)) = reader.next_line().await {
                trace!("yt-dlp stdout: {line}");
                if let Some(parsed) = parse_yt_dlp_line(task_id, &line) {
                    match parsed {
                        ParsedLine::Progress(progress) => {
                            last_progress = progress.clone();
                            let _ = stdout_progress_tx.send(progress).await;
                        }
                        ParsedLine::PostProcessing { .. } => {
                            last_progress.status = DownloadStatus::PostProcessing;
                            last_progress.percent = 100.0;
                            let _ = stdout_progress_tx.send(last_progress.clone()).await;
                        }
                        ParsedLine::Destination(path) => {
                            last_destination = Some(path);
                        }
                        ParsedLine::FinalFile(path) => {
                            final_file = Some(path);
                        }
                    }
                }
            }

            final_file.or(last_destination)
        });

        let status = tokio::select! {
            _ = cancel_token.cancelled() => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(LinkDropError::Cancelled(task_id));
            }
            res = child.wait() => res?,
        };

        let resolved_path = stdout_handle.await.ok().flatten();
        let stderr_text = stderr_handle.await.unwrap_or_default();

        if !status.success() {
            return Err(LinkDropError::ProcessFailed {
                code: status.code(),
                stderr: if stderr_text.trim().is_empty() {
                    "yt-dlp exited with a non-zero status".to_string()
                } else {
                    stderr_text
                },
            });
        }

        Ok(resolved_path.unwrap_or_else(|| request.output_dir.clone()))
    }

    async fn version(&self) -> Result<String> {
        probe_yt_dlp_version(&self.yt_dlp_path).await
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::model::QualityPreset;

    async fn create_fake_yt_dlp(dir: &std::path::Path) -> PathBuf {
        let script_path = dir.join("fake-yt-dlp");
        let script = r#"#!/bin/sh
if [ "$1" = "--version" ]; then
    echo "2026.12.19-fake"
    exit 0
fi

if [ "$1" = "--dump-json" ]; then
    echo '{"id":"demo42","title":"Fake Stream Video","uploader":"Test Creator","duration":125,"webpage_url":"https://example.com/watch?v=demo42","filesize_approx":2048000,"extractor_key":"Example"}'
    exit 0
fi

# Extract -P <dir> argument
OUT_DIR="."
PREV=""
for arg in "$@"; do
    if [ "$PREV" = "-P" ]; then
        OUT_DIR="$arg"
    fi
    PREV="$arg"
done

mkdir -p "$OUT_DIR"
TARGET="$OUT_DIR/Fake Stream Video.mp4"
echo "LINKDROP_PROGRESS|downloading| 25.0%|512000|2048000|NA|1024000.0| 1.00MiB/s|2|00:02|Fake Stream Video.mp4"
echo "LINKDROP_PROGRESS|downloading| 75.0%|1536000|2048000|NA|1024000.0| 1.00MiB/s|1|00:01|Fake Stream Video.mp4"
echo "LINKDROP_PROGRESS|finished|100.0%|2048000|2048000|NA|NA|NA|0|00:00|Fake Stream Video.mp4"
echo "LINKDROP_POSTPROCESS|started|Merger"
echo "fake video bytes" > "$TARGET"
echo "LINKDROP_FINAL_FILE:$TARGET"
exit 0
"#;
        tokio::fs::write(&script_path, script).await.unwrap();
        let mut perms = std::fs::metadata(&script_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script_path, perms).unwrap();
        script_path
    }

    #[tokio::test]
    async fn yt_dlp_engine_spawns_parses_metadata_and_streams_progress() {
        let dir = tempfile::tempdir().unwrap();
        let fake_bin = create_fake_yt_dlp(dir.path()).await;
        let out_dir = dir.path().join("downloads");

        let engine = YtDlpEngine::new(fake_bin, None);
        assert_eq!(engine.version().await.unwrap(), "2026.12.19-fake");

        let meta = engine
            .fetch_metadata("https://example.com/watch?v=demo42")
            .await
            .unwrap();
        assert_eq!(meta.title, "Fake Stream Video");
        assert_eq!(meta.duration_secs, Some(125));

        let task_id = Uuid::new_v4();
        let req = DownloadRequest::new(
            "https://example.com/watch?v=demo42",
            QualityPreset::Video1080p,
            out_dir.clone(),
        );
        let (tx, mut rx) = mpsc::channel(16);
        let final_path = engine
            .download(task_id, &req, tx, CancellationToken::new())
            .await
            .unwrap();

        assert!(final_path.is_file());
        assert_eq!(final_path, out_dir.join("Fake Stream Video.mp4"));

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        assert!(events.len() >= 3);
        assert!((events[0].percent - 25.0).abs() < 0.1);
        assert!((events[1].percent - 75.0).abs() < 0.1);
    }
}
