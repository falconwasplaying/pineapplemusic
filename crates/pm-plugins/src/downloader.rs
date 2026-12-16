//! Offline track downloader and local cache lookup (Pear Desktop downloader equivalent).

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use futures_util::StreamExt;
use pm_core::{AudioQuality, Plugin, PluginCategory, PluginMetadata, Track};
use pm_ytm::{YtmClient, YtmError};
use thiserror::Error;
use tokio::io::AsyncWriteExt;

/// Errors raised while downloading or indexing offline tracks.
#[derive(Debug, Error)]
pub enum DownloadError {
    #[error("failed to resolve audio stream: {0}")]
    Ytm(#[from] YtmError),
    #[error("network error while downloading track: {0}")]
    Http(#[from] reqwest::Error),
    #[error("unexpected HTTP status {0}")]
    HttpStatus(reqwest::StatusCode),
    #[error("downloaded audio stream was empty (0 bytes)")]
    EmptyStream,
    #[error("filesystem error: {0}")]
    Io(#[from] std::io::Error),
}

/// Plugin descriptor so users can toggle offline download support in Settings -> Plugins.
pub struct DownloaderPlugin;

#[async_trait]
impl Plugin for DownloaderPlugin {
    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            id: "downloader",
            name: "Offline Downloader",
            description: "Saves tracks as local M4A/WebM audio files for offline playback.",
            category: PluginCategory::Content,
            default_enabled: true,
        }
    }
}

/// Sanitizes a track filename segment for Windows/macOS/Linux paths.
pub fn sanitize_filename(input: &str) -> String {
    let cleaned: String = input
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "track".to_owned()
    } else {
        trimmed.chars().take(100).collect()
    }
}

/// Resolves the output extension from a resolved MIME type.
pub fn extension_for_mime(mime_type: &str) -> &'static str {
    if mime_type.contains("webm") {
        "webm"
    } else if mime_type.contains("ogg") {
        "ogg"
    } else {
        "m4a"
    }
}

/// Computes the canonical output path inside `downloads_dir`.
pub fn track_download_path(downloads_dir: &Path, track: &Track, ext: &str) -> PathBuf {
    let artist = sanitize_filename(&track.artists_display());
    let title = sanitize_filename(&track.title);
    let id = sanitize_filename(&track.video_id);
    downloads_dir.join(format!("{artist} - {title} [{id}].{ext}"))
}

/// Looks up an already-downloaded file for `video_id` in `downloads_dir`.
pub fn find_downloaded_track(downloads_dir: &Path, video_id: &str) -> Option<PathBuf> {
    let suffix_tag = format!("[{}].", sanitize_filename(video_id));
    let entries = std::fs::read_dir(downloads_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.contains(&suffix_tag) && !name.ends_with(".part") {
            return Some(path);
        }
    }
    None
}

/// Lists all locally downloaded audio filenames in `downloads_dir`.
pub fn list_downloaded_files(downloads_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(downloads_dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| matches!(e, "m4a" | "mp3" | "webm" | "ogg" | "flac" | "wav"))
        })
        .collect();
    paths.sort();
    paths
}

/// Downloads `track` into `downloads_dir` atomically via a `.part` temporary file.
pub async fn download_track(
    ytm: &YtmClient,
    track: &Track,
    downloads_dir: &Path,
    quality: AudioQuality,
) -> Result<PathBuf, DownloadError> {
    tokio::fs::create_dir_all(downloads_dir).await?;
    if let Some(existing) = find_downloaded_track(downloads_dir, &track.video_id) {
        return Ok(existing);
    }

    let stream = ytm.resolve_audio_stream(&track.video_id, quality).await?;
    let ext = extension_for_mime(&stream.mime_type);
    let final_path = track_download_path(downloads_dir, track, ext);
    let part_path = final_path.with_extension(format!("{ext}.part"));

    let mut file = tokio::fs::File::create(&part_path).await?;
    let mut downloaded: u64 = 0;

    let live_resp = stream.live_response.as_ref().and_then(|b| b.take());
    if !stream.initial_bytes.is_empty() {
        file.write_all(&stream.initial_bytes).await?;
        downloaded = stream.initial_bytes.len() as u64;
    }

    if stream.url.contains("googlevideo.com") {
        const CHUNK_SIZE: u64 = 1024 * 1024;
        let mut total = stream.content_length.unwrap_or(0);
        let had_live_resp = live_resp.is_some();
        let mut chunk_index: u32 = if had_live_resp {
            1
        } else if downloaded > 16_384 {
            2
        } else {
            u32::from(downloaded > 0)
        };

        if let Some(response) = live_resp {
            let mut byte_stream = response.bytes_stream();
            while let Some(chunk) = byte_stream.next().await {
                let bytes = chunk?;
                file.write_all(&bytes).await?;
                downloaded += bytes.len() as u64;
            }
        }

        let need_more = if total > 0 {
            downloaded < total
        } else {
            !had_live_resp || downloaded >= CHUNK_SIZE
        };
        if need_more {
            while total == 0 || downloaded < total {
                let end = if total > 0 {
                    (downloaded + CHUNK_SIZE - 1).min(total - 1)
                } else {
                    downloaded + CHUNK_SIZE - 1
                };
                let chunk_url =
                    pm_ytm::append_youtube_range(&stream.url, downloaded, end, chunk_index);
                let response =
                    pm_ytm::stream_get_request(ytm.http_client(), &chunk_url, stream.user_agent)
                        .send()
                        .await?;
                let status = response.status();
                if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && downloaded > 0 {
                    break;
                }
                if !status.is_success() && status != reqwest::StatusCode::PARTIAL_CONTENT {
                    return Err(DownloadError::HttpStatus(status));
                }
                if total == 0
                    && let Some(len) = response
                        .headers()
                        .get(reqwest::header::CONTENT_RANGE)
                        .and_then(|h| h.to_str().ok())
                        .and_then(|cr| cr.rsplit('/').next())
                        .and_then(|s| s.trim().parse::<u64>().ok())
                {
                    total = len;
                }

                let mut chunk_bytes: u64 = 0;
                let mut byte_stream = response.bytes_stream();
                while let Some(chunk) = byte_stream.next().await {
                    let bytes = chunk?;
                    file.write_all(&bytes).await?;
                    chunk_bytes += bytes.len() as u64;
                    downloaded += bytes.len() as u64;
                }
                chunk_index = chunk_index.wrapping_add(1);
                if chunk_bytes == 0
                    || (total > 0 && downloaded >= total)
                    || (total == 0 && chunk_bytes < CHUNK_SIZE)
                {
                    break;
                }
            }
        }
    } else if let Some(response) = live_resp {
        let mut byte_stream = response.bytes_stream();
        while let Some(chunk) = byte_stream.next().await {
            let bytes = chunk?;
            file.write_all(&bytes).await?;
            downloaded += bytes.len() as u64;
        }
    } else if stream.content_length.is_none_or(|len| downloaded < len) {
        let response = pm_ytm::stream_get_request(ytm.http_client(), &stream.url, stream.user_agent)
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(DownloadError::HttpStatus(response.status()));
        }
        if downloaded > 0 {
            // Non-YouTube plain fallback overwrites any probe prefix from offset 0 cleanly.
            use tokio::io::AsyncSeekExt;
            file.set_len(0).await?;
            file.seek(std::io::SeekFrom::Start(0)).await?;
            downloaded = 0;
        }
        let mut byte_stream = response.bytes_stream();
        while let Some(chunk) = byte_stream.next().await {
            let bytes = chunk?;
            file.write_all(&bytes).await?;
            downloaded += bytes.len() as u64;
        }
    }

    if downloaded == 0 {
        drop(file);
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(DownloadError::EmptyStream);
    }

    file.flush().await?;
    drop(file);

    tokio::fs::rename(&part_path, &final_path).await?;
    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use pm_core::ArtistRef;

    use super::*;

    #[test]
    fn sanitizes_windows_forbidden_filename_chars_and_finds_cached_tracks() {
        assert_eq!(sanitize_filename("AC/DC: Live?*"), "AC_DC_ Live__");

        let mut dir = std::env::temp_dir();
        dir.push(format!("pm_dl_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);

        let track = Track {
            video_id: "vid99".to_owned(),
            title: "Track: One".to_owned(),
            artists: vec![ArtistRef {
                id: None,
                name: "Artist/A".to_owned(),
            }],
            album: None,
            duration: None,
            thumbnails: Vec::new(),
            is_explicit: false,
        };
        let path = track_download_path(&dir, &track, "m4a");
        std::fs::write(&path, b"audio").unwrap();

        assert_eq!(find_downloaded_track(&dir, "vid99").as_ref(), Some(&path));
        assert_eq!(list_downloaded_files(&dir), vec![path]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
