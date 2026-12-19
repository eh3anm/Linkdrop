use std::path::PathBuf;
use std::sync::OnceLock;

use regex::Regex;
use serde::Deserialize;
use uuid::Uuid;

use crate::error::{LinkDropError, Result};
use crate::model::{DownloadProgress, DownloadStatus, MediaMetadata};
use crate::url_utils::{format_bytes, format_duration};

/// Prefix emitted by our structured `--progress-template` for download ticks.
pub const PROGRESS_PREFIX: &str = "LINKDROP_PROGRESS|";
/// Prefix emitted by our structured `--progress-template` for post-processing ticks.
pub const POSTPROCESS_PREFIX: &str = "LINKDROP_POSTPROCESS|";
/// Prefix emitted by `--print after_move:...` with the final output path.
pub const FINAL_FILE_PREFIX: &str = "LINKDROP_FINAL_FILE:";

/// Structured `yt-dlp` download `--progress-template` argument.
pub const YT_DLP_DOWNLOAD_TEMPLATE: &str = "download:LINKDROP_PROGRESS|%(progress.status)s|%(progress._percent_str)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress._speed_str)s|%(progress.eta)s|%(progress._eta_str)s|%(info._filename)s";

/// Structured `yt-dlp` postprocess `--progress-template` argument.
pub const YT_DLP_POSTPROCESS_TEMPLATE: &str =
    "postprocess:LINKDROP_POSTPROCESS|%(progress.status)s|%(progress.postprocessor)s";

/// `--print` argument that emits the resolved final file path after merging/remuxing.
pub const YT_DLP_FINAL_FILE_PRINT: &str = "after_move:LINKDROP_FINAL_FILE:%(filepath)s";

/// Events extracted from a single line of `yt-dlp` stdout.
#[derive(Debug, Clone, PartialEq)]
pub enum ParsedLine {
    Progress(DownloadProgress),
    PostProcessing { processor: String },
    Destination(PathBuf),
    FinalFile(PathBuf),
}

#[derive(Debug, Deserialize)]
struct RawYtDlpMetadata {
    id: Option<String>,
    title: Option<String>,
    uploader: Option<String>,
    channel: Option<String>,
    duration: Option<f64>,
    thumbnail: Option<String>,
    webpage_url: Option<String>,
    original_url: Option<String>,
    filesize: Option<u64>,
    filesize_approx: Option<u64>,
    extractor: Option<String>,
    extractor_key: Option<String>,
}

/// Parses `yt-dlp --dump-json` output into a normalized [`MediaMetadata`] struct.
pub fn parse_yt_dlp_metadata(raw_json: &str) -> Result<MediaMetadata> {
    let first_line = raw_json
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with('{'))
        .ok_or_else(|| LinkDropError::MetadataParse("empty or non-JSON metadata output".into()))?;

    let raw: RawYtDlpMetadata = serde_json::from_str(first_line)
        .map_err(|e| LinkDropError::MetadataParse(e.to_string()))?;

    let id = raw.id.unwrap_or_else(|| "unknown".to_string());
    let title = raw
        .title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| id.clone());
    let webpage_url = raw.webpage_url.or(raw.original_url).unwrap_or_default();

    Ok(MediaMetadata {
        id,
        title,
        uploader: raw.uploader.or(raw.channel),
        duration_secs: raw.duration.and_then(|d| {
            if d.is_finite() && d >= 0.0 {
                Some(d.round() as u64)
            } else {
                None
            }
        }),
        thumbnail: raw.thumbnail,
        webpage_url,
        filesize_approx: raw.filesize.or(raw.filesize_approx),
        extractor: raw.extractor_key.or(raw.extractor),
    })
}

/// Parses a single stdout line from `yt-dlp` into a [`ParsedLine`] if relevant.
pub fn parse_yt_dlp_line(task_id: Uuid, line: &str) -> Option<ParsedLine> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(rest) = trimmed.strip_prefix(FINAL_FILE_PREFIX) {
        let path = rest.trim();
        if !path.is_empty() && path != "NA" {
            return Some(ParsedLine::FinalFile(PathBuf::from(path)));
        }
        return None;
    }

    if let Some(rest) = trimmed.strip_prefix(PROGRESS_PREFIX) {
        return parse_structured_progress(task_id, rest).map(ParsedLine::Progress);
    }

    if let Some(rest) = trimmed.strip_prefix(POSTPROCESS_PREFIX) {
        let mut parts = rest.splitn(2, '|');
        let _status = parts.next().unwrap_or("");
        let processor = parts.next().unwrap_or("ffmpeg").trim().to_string();
        return Some(ParsedLine::PostProcessing { processor });
    }

    if let Some(dest) = parse_destination_line(trimmed) {
        return Some(ParsedLine::Destination(dest));
    }

    if trimmed.starts_with("[download]") {
        return parse_legacy_download_line(task_id, trimmed).map(ParsedLine::Progress);
    }

    if trimmed.starts_with("[Merger]")
        || trimmed.starts_with("[ExtractAudio]")
        || trimmed.starts_with("[Fixup")
        || trimmed.starts_with("[VideoRemuxer]")
    {
        return Some(ParsedLine::PostProcessing {
            processor: trimmed
                .split(']')
                .next()
                .unwrap_or("[PostProcess")
                .trim_start_matches('[')
                .to_string(),
        });
    }

    None
}

fn parse_structured_progress(task_id: Uuid, payload: &str) -> Option<DownloadProgress> {
    let parts: Vec<&str> = payload.splitn(10, '|').collect();
    if parts.len() < 9 {
        return None;
    }

    let status_raw = parts[0].trim();
    let percent_raw = parts[1].trim();
    let downloaded_bytes = parse_optional_u64(parts[2]);
    let total_bytes = parse_optional_u64(parts[3]).or_else(|| parse_optional_u64(parts[4]));
    let speed_bps = parse_optional_f64_as_u64(parts[5]);
    let speed_text =
        clean_na(parts[6]).or_else(|| speed_bps.map(|s| format!("{}/s", format_bytes(s))));
    let eta_secs = parse_optional_f64_as_u64(parts[7]);
    let eta_text = clean_na(parts[8]).or_else(|| eta_secs.map(format_duration));
    let filename = parts.get(9).and_then(|s| clean_na(s));

    let percent =
        parse_percent(percent_raw).unwrap_or_else(|| match (downloaded_bytes, total_bytes) {
            (Some(dl), Some(tot)) if tot > 0 => {
                ((dl as f64 / tot as f64) * 100.0).clamp(0.0, 100.0) as f32
            }
            _ if status_raw == "finished" => 100.0,
            _ => 0.0,
        });

    let status = match status_raw {
        "finished" => DownloadStatus::PostProcessing,
        _ => DownloadStatus::Downloading,
    };

    Some(DownloadProgress {
        task_id,
        percent: percent.clamp(0.0, 100.0),
        downloaded_bytes,
        total_bytes,
        speed_bytes_per_sec: speed_bps,
        speed_text,
        eta_secs,
        eta_text,
        status,
        filename,
    })
}

fn parse_legacy_download_line(task_id: Uuid, line: &str) -> Option<DownloadProgress> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"\[download\]\s+(\d+(?:\.\d+)?)%\s+of\s+~?\s*([^\s]+)(?:\s+at\s+([^\s]+))?(?:\s+ETA\s+([^\s]+))?",
        )
        .expect("valid progress regex")
    });

    let caps = re.captures(line)?;
    let percent = caps.get(1)?.as_str().parse::<f32>().ok()?.clamp(0.0, 100.0);
    let total_text = caps.get(2).map(|m| m.as_str());
    let speed_text = caps.get(3).and_then(|m| clean_na(m.as_str()));
    let eta_text = caps.get(4).and_then(|m| clean_na(m.as_str()));

    let total_bytes = total_text.and_then(parse_human_size);
    let downloaded_bytes = total_bytes.map(|t| ((t as f64) * (percent as f64 / 100.0)) as u64);

    Some(DownloadProgress {
        task_id,
        percent,
        downloaded_bytes,
        total_bytes,
        speed_bytes_per_sec: speed_text
            .as_deref()
            .and_then(|s| parse_human_size(s.trim_end_matches("/s"))),
        speed_text,
        eta_secs: eta_text.as_deref().and_then(parse_eta_text),
        eta_text,
        status: if percent >= 100.0 {
            DownloadStatus::PostProcessing
        } else {
            DownloadStatus::Downloading
        },
        filename: None,
    })
}

fn parse_destination_line(line: &str) -> Option<PathBuf> {
    if let Some(rest) = line.strip_prefix("[download] Destination:") {
        return Some(PathBuf::from(rest.trim()));
    }
    if let Some(rest) = line.strip_prefix("[ExtractAudio] Destination:") {
        return Some(PathBuf::from(rest.trim()));
    }
    if let Some(rest) = line.strip_prefix("[Merger] Merging formats into \"") {
        if let Some(path) = rest.strip_suffix('"') {
            return Some(PathBuf::from(path));
        }
    }
    if let Some(rest) = line.strip_prefix("[download] ") {
        if let Some(path) = rest.strip_suffix(" has already been downloaded") {
            return Some(PathBuf::from(path.trim()));
        }
    }
    None
}

fn clean_na(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("na")
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("unknown")
    {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn parse_optional_u64(raw: &str) -> Option<u64> {
    clean_na(raw)?.parse::<u64>().ok()
}

fn parse_optional_f64_as_u64(raw: &str) -> Option<u64> {
    let v = clean_na(raw)?.parse::<f64>().ok()?;
    if v.is_finite() && v >= 0.0 {
        Some(v.round() as u64)
    } else {
        None
    }
}

fn parse_percent(raw: &str) -> Option<f32> {
    clean_na(raw)?
        .trim_end_matches('%')
        .trim()
        .parse::<f32>()
        .ok()
}

fn parse_human_size(raw: &str) -> Option<u64> {
    let s = raw.trim();
    let idx = s.find(|c: char| !c.is_ascii_digit() && c != '.')?;
    let (num_part, unit_part) = s.split_at(idx);
    let value = num_part.parse::<f64>().ok()?;
    let mult = match unit_part.trim() {
        "B" => 1.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        "KB" | "kB" => 1_000.0,
        "MB" => 1_000_000.0,
        "GB" => 1_000_000_000.0,
        _ => return None,
    };
    Some((value * mult).round() as u64)
}

fn parse_eta_text(raw: &str) -> Option<u64> {
    let parts: Vec<&str> = raw.trim().split(':').collect();
    match parts.as_slice() {
        [m, s] => Some(m.parse::<u64>().ok()? * 60 + s.parse::<u64>().ok()?),
        [h, m, s] => Some(
            h.parse::<u64>().ok()? * 3600 + m.parse::<u64>().ok()? * 60 + s.parse::<u64>().ok()?,
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_yt_dlp_json_metadata() {
        let sample = r#"{"id":"abc123","title":"Rust Async Deep Dive","uploader":"Systems Lab","duration":612.4,"thumbnail":"https://i.ytimg.com/vi/abc123/maxresdefault.jpg","webpage_url":"https://www.youtube.com/watch?v=abc123","filesize_approx":42000000,"extractor_key":"Youtube"}"#;
        let meta = parse_yt_dlp_metadata(sample).unwrap();
        assert_eq!(meta.id, "abc123");
        assert_eq!(meta.title, "Rust Async Deep Dive");
        assert_eq!(meta.uploader.as_deref(), Some("Systems Lab"));
        assert_eq!(meta.duration_secs, Some(612));
        assert_eq!(meta.filesize_approx, Some(42_000_000));
        assert_eq!(meta.extractor.as_deref(), Some("Youtube"));
    }

    #[test]
    fn parses_structured_progress_line() {
        let task_id = Uuid::new_v4();
        let line = "LINKDROP_PROGRESS|downloading| 45.2%|4739563|10485760|NA|2097152.0| 2.00MiB/s|3|00:03|video.mp4";
        let parsed = parse_yt_dlp_line(task_id, line).unwrap();
        match parsed {
            ParsedLine::Progress(p) => {
                assert!((p.percent - 45.2).abs() < 0.01);
                assert_eq!(p.downloaded_bytes, Some(4_739_563));
                assert_eq!(p.total_bytes, Some(10_485_760));
                assert_eq!(p.speed_bytes_per_sec, Some(2_097_152));
                assert_eq!(p.speed_text.as_deref(), Some("2.00MiB/s"));
                assert_eq!(p.eta_secs, Some(3));
                assert_eq!(p.eta_text.as_deref(), Some("00:03"));
                assert_eq!(p.filename.as_deref(), Some("video.mp4"));
                assert_eq!(p.status, DownloadStatus::Downloading);
            }
            other => panic!("expected Progress, got {other:?}"),
        }
    }

    #[test]
    fn parses_legacy_download_line() {
        let task_id = Uuid::new_v4();
        let line = "[download]  72.5% of 20.00MiB at  4.00MiB/s ETA 00:02";
        let parsed = parse_yt_dlp_line(task_id, line).unwrap();
        match parsed {
            ParsedLine::Progress(p) => {
                assert!((p.percent - 72.5).abs() < 0.01);
                assert_eq!(p.total_bytes, Some(20 * 1024 * 1024));
                assert_eq!(p.eta_secs, Some(2));
                assert_eq!(p.speed_text.as_deref(), Some("4.00MiB/s"));
            }
            other => panic!("expected Progress, got {other:?}"),
        }
    }

    #[test]
    fn parses_final_file_and_destinations() {
        let task_id = Uuid::new_v4();
        assert_eq!(
            parse_yt_dlp_line(task_id, "LINKDROP_FINAL_FILE:/tmp/output/clip.mp4"),
            Some(ParsedLine::FinalFile(PathBuf::from("/tmp/output/clip.mp4")))
        );
        assert_eq!(
            parse_yt_dlp_line(
                task_id,
                "[Merger] Merging formats into \"/tmp/output/clip.mp4\""
            ),
            Some(ParsedLine::Destination(PathBuf::from(
                "/tmp/output/clip.mp4"
            )))
        );
        assert_eq!(
            parse_yt_dlp_line(task_id, "[ExtractAudio] Destination: /tmp/output/song.mp3"),
            Some(ParsedLine::Destination(PathBuf::from(
                "/tmp/output/song.mp3"
            )))
        );
    }
}
