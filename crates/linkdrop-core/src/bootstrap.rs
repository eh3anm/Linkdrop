use std::path::{Path, PathBuf};
use std::process::Stdio;

use directories::ProjectDirs;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tracing::{debug, info};

use crate::error::{LinkDropError, Result};

/// Default GitHub Releases base URL for downloading official `yt-dlp` binaries.
pub const DEFAULT_YT_DLP_RELEASE_BASE_URL: &str =
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download";

/// Source where an external engine binary was located.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BinarySource {
    /// Managed binary stored inside LinkDrop's local data directory.
    ManagedLocal,
    /// Discovered in the system `PATH`.
    SystemPath,
}

/// Resolved location and metadata for a binary (`yt-dlp` or `ffmpeg`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedBinary {
    pub path: PathBuf,
    pub source: BinarySource,
}

/// Snapshot of external engine availability on the current machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineStatus {
    pub yt_dlp: Option<ResolvedBinary>,
    pub yt_dlp_version: Option<String>,
    pub ffmpeg: Option<ResolvedBinary>,
    pub managed_bin_dir: PathBuf,
}

/// Result of a `yt-dlp` install or update operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateOutcome {
    pub binary_path: PathBuf,
    pub previous_version: Option<String>,
    pub current_version: Option<String>,
    pub downloaded_bytes: u64,
    pub message: String,
}

/// Manages discovery, automatic bootstrapping, and updating of `yt-dlp` and `ffmpeg`.
#[derive(Debug, Clone)]
pub struct EngineManager {
    bin_dir: PathBuf,
    release_base_url: String,
    search_system_path: bool,
}

impl EngineManager {
    /// Creates an [`EngineManager`] using the OS-standard local data directory for LinkDrop.
    pub fn new() -> Result<Self> {
        let bin_dir = default_managed_bin_dir()?;
        Ok(Self {
            bin_dir,
            release_base_url: DEFAULT_YT_DLP_RELEASE_BASE_URL.to_string(),
            search_system_path: true,
        })
    }

    /// Creates an [`EngineManager`] with a custom managed binary directory (useful for tests or portable mode).
    pub fn with_bin_dir(bin_dir: PathBuf) -> Self {
        Self {
            bin_dir,
            release_base_url: DEFAULT_YT_DLP_RELEASE_BASE_URL.to_string(),
            search_system_path: true,
        }
    }

    /// Overrides the release download base URL (useful for mirrors or offline test servers).
    pub fn with_release_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.release_base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    /// Controls whether `PATH` is searched when a managed binary is not present.
    pub fn with_system_path_lookup(mut self, enabled: bool) -> Self {
        self.search_system_path = enabled;
        self
    }

    /// Returns the managed local binary directory path.
    pub fn bin_dir(&self) -> &Path {
        &self.bin_dir
    }

    /// Expected managed `yt-dlp` binary path inside `bin_dir`.
    pub fn managed_yt_dlp_path(&self) -> PathBuf {
        self.bin_dir
            .join(yt_dlp_local_filename(std::env::consts::OS))
    }

    /// Expected managed `ffmpeg` binary path inside `bin_dir`.
    pub fn managed_ffmpeg_path(&self) -> PathBuf {
        self.bin_dir
            .join(ffmpeg_local_filename(std::env::consts::OS))
    }

    /// Resolves `yt-dlp` by checking LinkDrop's managed bin directory first, then `PATH`.
    pub fn resolve_yt_dlp(&self) -> Option<ResolvedBinary> {
        let local = self.managed_yt_dlp_path();
        if local.is_file() {
            return Some(ResolvedBinary {
                path: local,
                source: BinarySource::ManagedLocal,
            });
        }
        if self.search_system_path {
            if let Ok(path) = which::which("yt-dlp") {
                return Some(ResolvedBinary {
                    path,
                    source: BinarySource::SystemPath,
                });
            }
        }
        None
    }

    /// Resolves `ffmpeg` by checking LinkDrop's managed bin directory first, then `PATH`.
    pub fn resolve_ffmpeg(&self) -> Option<ResolvedBinary> {
        let local = self.managed_ffmpeg_path();
        if local.is_file() {
            return Some(ResolvedBinary {
                path: local,
                source: BinarySource::ManagedLocal,
            });
        }
        if self.search_system_path {
            if let Ok(path) = which::which("ffmpeg") {
                return Some(ResolvedBinary {
                    path,
                    source: BinarySource::SystemPath,
                });
            }
        }
        None
    }

    /// Inspects current availability and version of `yt-dlp` and `ffmpeg`.
    pub async fn status(&self) -> EngineStatus {
        let yt_dlp = self.resolve_yt_dlp();
        let yt_dlp_version = match &yt_dlp {
            Some(bin) => probe_yt_dlp_version(&bin.path).await.ok(),
            None => None,
        };
        let ffmpeg = self.resolve_ffmpeg();

        EngineStatus {
            yt_dlp,
            yt_dlp_version,
            ffmpeg,
            managed_bin_dir: self.bin_dir.clone(),
        }
    }

    /// Ensures `yt-dlp` is available, automatically downloading the official release binary
    /// into LinkDrop's local bin directory if missing.
    pub async fn ensure_yt_dlp(&self) -> Result<ResolvedBinary> {
        if let Some(found) = self.resolve_yt_dlp() {
            debug!(
                "Found yt-dlp at {} ({:?})",
                found.path.display(),
                found.source
            );
            return Ok(found);
        }

        info!("yt-dlp not found locally or in PATH; downloading latest official release...");
        let outcome = self.download_latest_yt_dlp().await?;
        Ok(ResolvedBinary {
            path: outcome.binary_path,
            source: BinarySource::ManagedLocal,
        })
    }

    /// Downloads the latest official `yt-dlp` release binary for the current OS and architecture
    /// into LinkDrop's managed local bin directory.
    pub async fn download_latest_yt_dlp(&self) -> Result<UpdateOutcome> {
        let os = std::env::consts::OS;
        let arch = std::env::consts::ARCH;
        let asset = yt_dlp_asset_name(os, arch)?;
        let url = format!("{}/{asset}", self.release_base_url);

        let previous_version = match self.resolve_yt_dlp() {
            Some(existing) => probe_yt_dlp_version(&existing.path).await.ok(),
            None => None,
        };

        tokio::fs::create_dir_all(&self.bin_dir).await?;
        let target_path = self.managed_yt_dlp_path();
        let tmp_path = self
            .bin_dir
            .join(format!(".{}.download.tmp", yt_dlp_local_filename(os)));

        info!("Downloading yt-dlp from {url}");
        let client = reqwest::Client::builder()
            .user_agent(format!("LinkDrop/{}", env!("CARGO_PKG_VERSION")))
            .build()?;

        let response = client.get(&url).send().await?;
        if !response.status().is_success() {
            return Err(LinkDropError::BootstrapFailed(format!(
                "download from {url} failed with HTTP {}",
                response.status()
            )));
        }

        let mut file = tokio::fs::File::create(&tmp_path).await?;
        let mut stream = response.bytes_stream();
        let mut downloaded_bytes: u64 = 0;

        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            downloaded_bytes += chunk.len() as u64;
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        drop(file);

        if downloaded_bytes == 0 {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(LinkDropError::BootstrapFailed(
                "downloaded yt-dlp binary was empty".into(),
            ));
        }

        set_executable_permissions(&tmp_path)?;

        // On Windows, rename over an existing file can fail; remove target first if present.
        if target_path.exists() {
            let _ = tokio::fs::remove_file(&target_path).await;
        }
        tokio::fs::rename(&tmp_path, &target_path).await?;

        let current_version = probe_yt_dlp_version(&target_path).await.ok();
        let message = match (&previous_version, &current_version) {
            (Some(prev), Some(curr)) if prev == curr => {
                format!("yt-dlp is up to date ({curr})")
            }
            (Some(prev), Some(curr)) => format!("Updated yt-dlp from {prev} to {curr}"),
            (None, Some(curr)) => format!("Installed yt-dlp {curr}"),
            _ => format!("Installed yt-dlp to {}", target_path.display()),
        };

        Ok(UpdateOutcome {
            binary_path: target_path,
            previous_version,
            current_version,
            downloaded_bytes,
            message,
        })
    }

    /// Updates `yt-dlp`.
    ///
    /// If a managed local binary exists, first attempts `yt-dlp -U`; if that fails or if no
    /// managed binary exists yet, downloads the latest release binary directly from GitHub.
    pub async fn update_yt_dlp(&self) -> Result<UpdateOutcome> {
        let managed = self.managed_yt_dlp_path();
        if managed.is_file() {
            let previous_version = probe_yt_dlp_version(&managed).await.ok();
            let output = Command::new(&managed)
                .arg("-U")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .await;

            if let Ok(out) = output {
                if out.status.success() {
                    let current_version = probe_yt_dlp_version(&managed).await.ok();
                    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    return Ok(UpdateOutcome {
                        binary_path: managed,
                        previous_version,
                        current_version,
                        downloaded_bytes: 0,
                        message: if stdout.is_empty() {
                            "yt-dlp self-update succeeded".to_string()
                        } else {
                            stdout
                        },
                    });
                }
            }
        }

        // Fall back to fresh download from GitHub Releases into the managed local bin dir.
        self.download_latest_yt_dlp().await
    }
}

/// Returns the default OS-specific local binary directory for LinkDrop.
pub fn default_managed_bin_dir() -> Result<PathBuf> {
    let dirs = ProjectDirs::from("io", "linkdrop", "LinkDrop").ok_or_else(|| {
        LinkDropError::BootstrapFailed("could not determine local data directory".into())
    })?;
    Ok(dirs.data_local_dir().join("bin"))
}

/// Returns the default user downloads directory (falling back to the current directory).
pub fn default_download_dir() -> PathBuf {
    if let Some(user_dirs) = directories::UserDirs::new() {
        if let Some(dl) = user_dirs.download_dir() {
            return dl.to_path_buf();
        }
        return user_dirs.home_dir().join("Downloads");
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Maps `(os, arch)` to the official `yt-dlp` GitHub Release binary filename.
pub fn yt_dlp_asset_name(os: &str, arch: &str) -> Result<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Ok("yt-dlp_linux"),
        ("linux", "aarch64") => Ok("yt-dlp_linux_aarch64"),
        ("linux", "arm") => Ok("yt-dlp_linux_armv7l"),
        ("macos", "x86_64" | "aarch64") => Ok("yt-dlp_macos"),
        ("windows", "x86_64") => Ok("yt-dlp.exe"),
        ("windows", "aarch64") => Ok("yt-dlp_arm64.exe"),
        ("windows", "x86") => Ok("yt-dlp_x86.exe"),
        _ => Err(LinkDropError::UnsupportedPlatform {
            os: os.to_string(),
            arch: arch.to_string(),
        }),
    }
}

/// Local filename used for the managed `yt-dlp` binary.
pub fn yt_dlp_local_filename(os: &str) -> &'static str {
    if os == "windows" {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    }
}

/// Local filename used for a managed `ffmpeg` binary.
pub fn ffmpeg_local_filename(os: &str) -> &'static str {
    if os == "windows" {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    }
}

/// Runs `<yt-dlp> --version` and returns the trimmed version string.
pub async fn probe_yt_dlp_version(binary_path: &Path) -> Result<String> {
    let output = Command::new(binary_path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await?;

    if !output.status.success() {
        return Err(LinkDropError::ProcessFailed {
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(unix)]
fn set_executable_permissions(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path)?.permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms)?;
    Ok(())
}

#[cfg(not(unix))]
fn set_executable_permissions(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    #[test]
    fn maps_official_yt_dlp_release_assets() {
        assert_eq!(
            yt_dlp_asset_name("linux", "x86_64").unwrap(),
            "yt-dlp_linux"
        );
        assert_eq!(
            yt_dlp_asset_name("linux", "aarch64").unwrap(),
            "yt-dlp_linux_aarch64"
        );
        assert_eq!(
            yt_dlp_asset_name("macos", "aarch64").unwrap(),
            "yt-dlp_macos"
        );
        assert_eq!(
            yt_dlp_asset_name("macos", "x86_64").unwrap(),
            "yt-dlp_macos"
        );
        assert_eq!(
            yt_dlp_asset_name("windows", "x86_64").unwrap(),
            "yt-dlp.exe"
        );
        assert!(yt_dlp_asset_name("freebsd", "riscv64").is_err());
    }

    #[tokio::test]
    async fn resolves_managed_local_binary_before_path() {
        let dir = tempfile::tempdir().unwrap();
        let manager =
            EngineManager::with_bin_dir(dir.path().to_path_buf()).with_system_path_lookup(false);

        assert!(manager.resolve_yt_dlp().is_none());

        let bin_path = manager.managed_yt_dlp_path();
        tokio::fs::write(&bin_path, b"#!/bin/sh\necho 2026.12.19\n")
            .await
            .unwrap();
        set_executable_permissions(&bin_path).unwrap();

        let resolved = manager.resolve_yt_dlp().unwrap();
        assert_eq!(resolved.source, BinarySource::ManagedLocal);
        assert_eq!(resolved.path, bin_path);

        let status = manager.status().await;
        assert_eq!(status.yt_dlp_version.as_deref(), Some("2026.12.19"));
    }

    #[tokio::test]
    async fn downloads_yt_dlp_from_local_mock_release_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let script_body = b"#!/bin/sh\necho 2026.12.19-test\n";
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut req_buf = [0u8; 1024];
            let _ = socket.read(&mut req_buf).await;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                script_body.len()
            );
            socket.write_all(header.as_bytes()).await.unwrap();
            socket.write_all(script_body).await.unwrap();
            let _ = socket.shutdown().await;
        });

        let dir = tempfile::tempdir().unwrap();
        let manager = EngineManager::with_bin_dir(dir.path().to_path_buf())
            .with_release_base_url(format!("http://{addr}"))
            .with_system_path_lookup(false);

        let outcome = manager.download_latest_yt_dlp().await.unwrap();
        server.await.unwrap();

        assert!(outcome.binary_path.is_file());
        assert_eq!(outcome.downloaded_bytes, script_body.len() as u64);
        assert_eq!(outcome.current_version.as_deref(), Some("2026.12.19-test"));
    }
}
