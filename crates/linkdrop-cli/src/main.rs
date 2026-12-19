use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command as StdCommand, ExitCode};
use std::sync::Arc;
use std::time::Duration;

use clap::{Parser, Subcommand};
use console::style;
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use linkdrop_core::{
    default_download_dir, extract_urls_from_text, format_bytes, format_duration, BinarySource,
    DownloadEngine, DownloadRequest, DownloadStatus, EngineManager, MockEngine, MockEngineConfig,
    QualityPreset, QueueEvent, QueueManager, YtDlpEngine,
};
use uuid::Uuid;

/// LinkDrop (`ldrop`) — Minimalist universal media downloader powered by yt-dlp.
#[derive(Debug, Parser)]
#[command(
    name = "ldrop",
    version,
    about = "Drop. Download. Done. — Minimalist universal media downloader",
    args_conflicts_with_subcommands = true,
    subcommand_negates_reqs = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// One or more media URLs to download.
    #[arg(value_name = "URL")]
    urls: Vec<String>,

    /// Read URLs from a text file (one URL per line).
    #[arg(short = 'i', long = "input", value_name = "FILE")]
    input_file: Option<PathBuf>,

    /// Extract audio only (MP3 by default, or use `-q m4a`).
    #[arg(short = 'a', long = "audio")]
    audio: bool,

    /// Quality preset: best, 1080p, 720p, mp3, m4a.
    #[arg(short = 'q', long = "quality", value_name = "PRESET")]
    quality: Option<String>,

    /// Output directory (defaults to your Downloads folder).
    #[arg(short = 'o', long = "output", value_name = "DIR")]
    output_dir: Option<PathBuf>,

    /// Maximum concurrent downloads.
    #[arg(short = 'c', long = "concurrency", default_value_t = 3)]
    concurrency: usize,

    /// Use the built-in offline mock engine (for testing without network).
    #[arg(long = "mock", global = true)]
    mock: bool,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Manage the yt-dlp and ffmpeg engine binaries.
    Engine {
        #[command(subcommand)]
        action: EngineAction,
    },
    /// Inspect media metadata for a URL without downloading.
    Info {
        /// Media URL to inspect.
        url: String,
    },
    /// Launch the interactive LinkDrop terminal UI (`ldrop-tui`).
    Tui {
        /// Output directory passed to the TUI.
        #[arg(short = 'o', long = "output")]
        output_dir: Option<PathBuf>,
        /// Maximum concurrent downloads.
        #[arg(short = 'c', long = "concurrency", default_value_t = 3)]
        concurrency: usize,
    },
}

#[derive(Debug, Subcommand)]
enum EngineAction {
    /// Show detected yt-dlp / ffmpeg paths and versions.
    Status,
    /// Download or self-update yt-dlp to the latest official release.
    Update,
    /// Ensure yt-dlp is installed (downloads it automatically if missing).
    Bootstrap,
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_target(false)
        .init();

    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{} {}", style("error:").red().bold(), err);
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<(), String> {
    if let Some(cmd) = cli.command {
        return match cmd {
            Commands::Engine { action } => handle_engine(action).await,
            Commands::Info { url } => handle_info(&url, cli.mock).await,
            Commands::Tui {
                output_dir,
                concurrency,
            } => handle_tui(output_dir, concurrency, cli.mock),
        };
    }

    let mut urls = cli.urls;
    if let Some(file_path) = cli.input_file {
        let content = tokio::fs::read_to_string(&file_path)
            .await
            .map_err(|e| format!("failed to read '{}': {e}", file_path.display()))?;
        urls.extend(extract_urls_from_text(&content));
    }

    if urls.is_empty() {
        return Err(
            "no URLs provided. Usage: ldrop <URL> [-a] [-q 1080p] or `ldrop --help`".to_string(),
        );
    }

    let quality = resolve_quality(cli.audio, cli.quality.as_deref())?;
    let output_dir = cli.output_dir.unwrap_or_else(default_download_dir);
    let engine = build_engine(cli.mock).await?;

    download_urls(engine, urls, quality, output_dir, cli.concurrency).await
}

fn resolve_quality(audio: bool, quality_arg: Option<&str>) -> Result<QualityPreset, String> {
    if let Some(raw) = quality_arg {
        let parsed = raw.parse::<QualityPreset>().map_err(|e| e.to_string())?;
        if audio && !parsed.is_audio_only() {
            return Ok(QualityPreset::AudioMp3);
        }
        return Ok(parsed);
    }
    if audio {
        Ok(QualityPreset::AudioMp3)
    } else {
        Ok(QualityPreset::BestVideo)
    }
}

async fn build_engine(mock: bool) -> Result<Arc<dyn DownloadEngine>, String> {
    if mock {
        return Ok(Arc::new(MockEngine::new(MockEngineConfig {
            steps: 10,
            step_delay: Duration::from_millis(30),
            total_bytes: 12 * 1024 * 1024,
            create_output_file: true,
        })));
    }

    let manager = EngineManager::new().map_err(|e| e.to_string())?;
    if manager.resolve_yt_dlp().is_none() {
        println!(
            "{} yt-dlp not found — bootstrapping latest official release...",
            style("→").cyan().bold()
        );
    }
    let engine = YtDlpEngine::auto_bootstrap(&manager)
        .await
        .map_err(|e| e.to_string())?;
    Ok(Arc::new(engine))
}

async fn handle_engine(action: EngineAction) -> Result<(), String> {
    let manager = EngineManager::new().map_err(|e| e.to_string())?;
    match action {
        EngineAction::Status => {
            let status = manager.status().await;
            println!("{}", style("LinkDrop Engine Status").bold().cyan());
            println!(
                "  Managed bin dir : {}",
                style(status.managed_bin_dir.display()).dim()
            );
            match status.yt_dlp {
                Some(bin) => {
                    let src = match bin.source {
                        BinarySource::ManagedLocal => "managed",
                        BinarySource::SystemPath => "PATH",
                    };
                    let ver = status.yt_dlp_version.as_deref().unwrap_or("unknown");
                    println!(
                        "  yt-dlp          : {} {} ({src})",
                        style("OK").green().bold(),
                        bin.path.display()
                    );
                    println!("  yt-dlp version  : {}", style(ver).bold());
                }
                None => {
                    println!(
                        "  yt-dlp          : {} (run `ldrop engine update` to install)",
                        style("MISSING").yellow().bold()
                    );
                }
            }
            match status.ffmpeg {
                Some(bin) => {
                    let src = match bin.source {
                        BinarySource::ManagedLocal => "managed",
                        BinarySource::SystemPath => "PATH",
                    };
                    println!(
                        "  ffmpeg          : {} {} ({src})",
                        style("OK").green().bold(),
                        bin.path.display()
                    );
                }
                None => {
                    println!(
                        "  ffmpeg          : {} (recommended for merging 1080p+/MP3 audio)",
                        style("NOT FOUND").yellow().bold()
                    );
                }
            }
            Ok(())
        }
        EngineAction::Update => {
            let spinner = ProgressBar::new_spinner();
            spinner.set_style(
                ProgressStyle::with_template("{spinner:.cyan} {msg}")
                    .expect("valid spinner template"),
            );
            spinner.enable_steady_tick(Duration::from_millis(80));
            spinner.set_message("Updating yt-dlp...");

            let outcome = manager.update_yt_dlp().await.map_err(|e| e.to_string())?;
            spinner.finish_and_clear();

            println!("{} {}", style("✓").green().bold(), outcome.message);
            println!("  Path: {}", style(outcome.binary_path.display()).dim());
            Ok(())
        }
        EngineAction::Bootstrap => {
            let bin = manager.ensure_yt_dlp().await.map_err(|e| e.to_string())?;
            println!(
                "{} yt-dlp ready at {}",
                style("✓").green().bold(),
                bin.path.display()
            );
            Ok(())
        }
    }
}

async fn handle_info(url: &str, mock: bool) -> Result<(), String> {
    let engine = build_engine(mock).await?;
    let spinner = ProgressBar::new_spinner();
    spinner.set_style(
        ProgressStyle::with_template("{spinner:.cyan} {msg}").expect("valid spinner template"),
    );
    spinner.enable_steady_tick(Duration::from_millis(80));
    spinner.set_message("Fetching media metadata...");

    let meta = engine
        .fetch_metadata(url)
        .await
        .map_err(|e| e.to_string())?;
    spinner.finish_and_clear();

    println!("{}", style(&meta.title).bold().cyan());
    if let Some(uploader) = meta.uploader {
        println!("  Channel  : {uploader}");
    }
    if let Some(dur) = meta.duration_secs {
        println!("  Duration : {}", format_duration(dur));
    }
    if let Some(size) = meta.filesize_approx {
        println!("  Size     : ~{}", format_bytes(size));
    }
    if let Some(extractor) = meta.extractor {
        println!("  Source   : {extractor}");
    }
    println!("  URL      : {}", meta.webpage_url);
    Ok(())
}

fn handle_tui(output_dir: Option<PathBuf>, concurrency: usize, mock: bool) -> Result<(), String> {
    let tui_name = if cfg!(windows) {
        "ldrop-tui.exe"
    } else {
        "ldrop-tui"
    };

    let candidate = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join(tui_name)))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(tui_name));

    let mut cmd = StdCommand::new(&candidate);
    cmd.arg("--concurrency").arg(concurrency.to_string());
    if let Some(dir) = output_dir {
        cmd.arg("--output").arg(dir);
    }
    if mock {
        cmd.arg("--mock");
    }

    let status = cmd.status().map_err(|e| {
        format!(
            "failed to launch `{}`: {e}. Build or install `linkdrop-tui` first.",
            candidate.display()
        )
    })?;

    if status.success() {
        Ok(())
    } else {
        Err(format!("ldrop-tui exited with status {status}"))
    }
}

async fn download_urls(
    engine: Arc<dyn DownloadEngine>,
    urls: Vec<String>,
    quality: QualityPreset,
    output_dir: PathBuf,
    concurrency: usize,
) -> Result<(), String> {
    let queue = QueueManager::new(engine, concurrency);
    let mut events = queue.subscribe();

    println!(
        "{} LinkDrop · {} · saving to {}",
        style("↓").cyan().bold(),
        style(quality.label()).bold(),
        style(output_dir.display()).dim()
    );

    let multi = MultiProgress::new();
    let bar_style = ProgressStyle::with_template(
        "{spinner:.cyan} {prefix:.bold} [{bar:28.cyan/blue}] {percent:>3}% · {msg}",
    )
    .expect("valid progress template")
    .progress_chars("━╸─");

    let mut bars: HashMap<Uuid, ProgressBar> = HashMap::new();
    let mut titles: HashMap<Uuid, String> = HashMap::new();
    let mut pending = 0usize;

    for raw_url in urls {
        let req = DownloadRequest::new(raw_url.clone(), quality, output_dir.clone());
        match queue.enqueue(req).await {
            Ok(task) => {
                let pb = multi.add(ProgressBar::new(100));
                pb.set_style(bar_style.clone());
                pb.enable_steady_tick(Duration::from_millis(100));
                pb.set_prefix(truncate_label(&task.request.url, 34));
                pb.set_message("Queued");
                titles.insert(task.id, task.request.url.clone());
                bars.insert(task.id, pb);
                pending += 1;
            }
            Err(err) => {
                eprintln!(
                    "{} Skipping '{}': {err}",
                    style("!").yellow().bold(),
                    raw_url
                );
            }
        }
    }

    if pending == 0 {
        return Err("no valid URLs were enqueued".to_string());
    }

    let mut failures = 0usize;

    loop {
        if pending == 0 {
            break;
        }

        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                for id in bars.keys().copied().collect::<Vec<_>>() {
                    let _ = queue.cancel(id).await;
                }
                for pb in bars.values() {
                    pb.abandon_with_message("Cancelled");
                }
                return Err("download cancelled by user".to_string());
            }
            event = events.recv() => {
                match event {
                    Ok(QueueEvent::MetadataFetched { task_id, metadata }) => {
                        let label = truncate_label(&metadata.title, 34);
                        titles.insert(task_id, metadata.title);
                        if let Some(pb) = bars.get(&task_id) {
                            pb.set_prefix(label);
                            pb.set_message("Starting...");
                        }
                    }
                    Ok(QueueEvent::ProgressUpdated { progress }) => {
                        if let Some(pb) = bars.get(&progress.task_id) {
                            pb.set_position(progress.percent.round() as u64);
                            let speed = progress.speed_text.as_deref().unwrap_or("--");
                            let eta = progress.eta_text.as_deref().unwrap_or("--");
                            let msg = match progress.status {
                                DownloadStatus::PostProcessing => "Processing...".to_string(),
                                _ => format!("{speed} · ETA {eta}"),
                            };
                            pb.set_message(msg);
                        }
                    }
                    Ok(QueueEvent::TaskStatusChanged { task_id, status }) => {
                        if let Some(pb) = bars.get(&task_id) {
                            match status {
                                DownloadStatus::FetchingMetadata => pb.set_message("Fetching info..."),
                                DownloadStatus::PostProcessing => pb.set_message("Processing..."),
                                _ => {}
                            }
                        }
                    }
                    Ok(QueueEvent::TaskCompleted { task_id, output_path }) => {
                        pending = pending.saturating_sub(1);
                        if let Some(pb) = bars.get(&task_id) {
                            pb.set_position(100);
                            pb.finish_with_message(format!(
                                "{} {}",
                                style("Done").green().bold(),
                                style(output_path.display()).dim()
                            ));
                        }
                    }
                    Ok(QueueEvent::TaskFailed { task_id, error }) => {
                        pending = pending.saturating_sub(1);
                        failures += 1;
                        if let Some(pb) = bars.get(&task_id) {
                            pb.abandon_with_message(format!(
                                "{} {error}",
                                style("Failed").red().bold()
                            ));
                        }
                    }
                    Ok(QueueEvent::TaskCancelled { task_id }) => {
                        pending = pending.saturating_sub(1);
                        if let Some(pb) = bars.get(&task_id) {
                            pb.abandon_with_message("Cancelled");
                        }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }

    if failures > 0 {
        Err(format!("{failures} download(s) failed"))
    } else {
        Ok(())
    }
}

fn truncate_label(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        text.to_string()
    } else {
        let prefix: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{prefix}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quick_download_flags() {
        let cli = Cli::try_parse_from(["ldrop", "https://example.com/v", "-a"]).unwrap();
        assert_eq!(cli.urls, vec!["https://example.com/v"]);
        assert!(cli.audio);
        assert_eq!(
            resolve_quality(cli.audio, cli.quality.as_deref()).unwrap(),
            QualityPreset::AudioMp3
        );
    }

    #[test]
    fn parses_quality_preset_flag() {
        let cli = Cli::try_parse_from(["ldrop", "https://example.com/v", "-q", "1080p"]).unwrap();
        assert_eq!(
            resolve_quality(cli.audio, cli.quality.as_deref()).unwrap(),
            QualityPreset::Video1080p
        );
    }

    #[test]
    fn parses_engine_update_subcommand() {
        let cli = Cli::try_parse_from(["ldrop", "engine", "update"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Engine {
                action: EngineAction::Update
            })
        ));
    }

    #[test]
    fn parses_tui_subcommand() {
        let cli = Cli::try_parse_from(["ldrop", "tui"]).unwrap();
        assert!(matches!(cli.command, Some(Commands::Tui { .. })));
    }
}
