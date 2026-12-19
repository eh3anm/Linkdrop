use std::collections::HashSet;
use url::Url;

use crate::error::{LinkDropError, Result};

/// Validates that a string is a syntactically valid `http` or `https` URL.
pub fn validate_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(LinkDropError::InvalidUrl("URL cannot be empty".into()));
    }

    let parsed =
        Url::parse(trimmed).map_err(|e| LinkDropError::InvalidUrl(format!("'{trimmed}': {e}")))?;

    match parsed.scheme() {
        "http" | "https" if parsed.host_str().is_some() => Ok(parsed.into()),
        _ => Err(LinkDropError::InvalidUrl(format!(
            "'{trimmed}' must be an http:// or https:// URL with a host"
        ))),
    }
}

/// Extracts unique, valid HTTP/HTTPS URLs from arbitrary pasted text or `.txt` file content.
///
/// Supports newline-separated lists, comment lines starting with `#`, whitespace-separated links,
/// and URLs wrapped in angle brackets or quotes.
pub fn extract_urls_from_text(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut urls = Vec::new();

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        for token in trimmed.split_whitespace() {
            let cleaned = token.trim_matches(|c: char| {
                matches!(
                    c,
                    '<' | '>' | '"' | '\'' | '(' | ')' | '[' | ']' | ',' | ';'
                )
            });
            if cleaned.starts_with("http://") || cleaned.starts_with("https://") {
                if let Ok(valid) = validate_url(cleaned) {
                    if seen.insert(valid.clone()) {
                        urls.push(valid);
                    }
                }
            }
        }
    }

    urls
}

/// Formats a byte count into a clean human-readable string (e.g., `14.2 MiB`).
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut val = bytes as f64;
    let mut unit = 0;
    while val >= 1024.0 && unit < UNITS.len() - 1 {
        val /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{val:.1} {}", UNITS[unit])
    }
}

/// Formats a duration in seconds into `MM:SS` or `HH:MM:SS`.
pub fn format_duration(secs: u64) -> String {
    let hours = secs / 3600;
    let minutes = (secs % 3600) / 60;
    let seconds = secs % 60;
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_http_and_https_urls() {
        assert!(validate_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ").is_ok());
        assert!(validate_url("http://example.com/video.mp4").is_ok());
        assert!(validate_url("ftp://example.com/file").is_err());
        assert!(validate_url("not a url").is_err());
        assert!(validate_url("   ").is_err());
    }

    #[test]
    fn extracts_deduplicated_urls_from_text() {
        let input = r#"
            # Favorite clips
            https://example.com/watch?v=1
            Check out <https://example.com/watch?v=2>, and duplicate https://example.com/watch?v=1
            invalid-line
            http://media.test/clip.mp4
        "#;

        let extracted = extract_urls_from_text(input);
        assert_eq!(
            extracted,
            vec![
                "https://example.com/watch?v=1",
                "https://example.com/watch?v=2",
                "http://media.test/clip.mp4",
            ]
        );
    }

    #[test]
    fn formats_bytes_and_duration() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024 * 1024 * 5), "5.0 MiB");
        assert_eq!(format_duration(65), "01:05");
        assert_eq!(format_duration(3661), "01:01:01");
    }
}
