//! `linkdrop-core`: Async media download engine, auto-bootstrapper, and queue manager for LinkDrop.

pub mod bootstrap;
pub mod engine;
pub mod error;
pub mod mock;
pub mod model;
pub mod parser;
pub mod queue;
pub mod url_utils;
pub mod yt_dlp;

pub use bootstrap::{
    default_download_dir, default_managed_bin_dir, yt_dlp_asset_name, BinarySource, EngineManager,
    EngineStatus, ResolvedBinary, UpdateOutcome,
};
pub use engine::DownloadEngine;
pub use error::{LinkDropError, Result};
pub use mock::{MockEngine, MockEngineConfig};
pub use model::{
    DownloadProgress, DownloadRequest, DownloadStatus, MediaMetadata, QualityPreset, QueueEvent,
    TaskSnapshot,
};
pub use parser::{parse_yt_dlp_line, parse_yt_dlp_metadata, ParsedLine};
pub use queue::QueueManager;
pub use url_utils::{extract_urls_from_text, format_bytes, format_duration, validate_url};
pub use yt_dlp::YtDlpEngine;
