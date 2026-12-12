//! Synced LRC (LRCLIB) and plain YouTube Music lyrics fetcher.

use std::time::Duration;

use async_trait::async_trait;
use pm_core::{
    LyricLine, Lyrics, Plugin, PluginCategory, PluginCommand, PluginContext, PluginEvent,
    PluginMetadata, Track,
};
use pm_ytm::YtmClient;
use serde::Deserialize;
use tokio::sync::RwLock;
use tracing::debug;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrcLibResponse {
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
}

/// Fetches synced lyrics from LRCLIB with fallback to YouTube Music's lyrics endpoint.
pub struct LyricsPlugin {
    http: reqwest::Client,
    ytm: RwLock<Option<YtmClient>>,
}

impl LyricsPlugin {
    pub fn new(ytm: Option<YtmClient>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .build()
            .unwrap_or_default();
        Self {
            http,
            ytm: RwLock::new(ytm),
        }
    }

    /// Updates the live YouTube Music client used as fallback when LRCLIB has no match.
    pub async fn set_ytm(&self, client: YtmClient) {
        *self.ytm.write().await = Some(client);
    }

    /// Parses standard `[mm:ss.xx]` or `[mm:ss.xxx]` LRC text into chronological [`LyricLine`] entries.
    pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
        let mut lines = Vec::new();
        for raw_line in lrc.lines() {
            let mut rest = raw_line.trim();
            if rest.is_empty() {
                continue;
            }
            let mut timestamps = Vec::new();
            while rest.starts_with('[') {
                let Some(close_idx) = rest.find(']') else {
                    break;
                };
                let tag = &rest[1..close_idx];
                if let Some(ts) = parse_lrc_timestamp(tag) {
                    timestamps.push(ts);
                }
                rest = rest[close_idx + 1..].trim_start();
            }
            if timestamps.is_empty() {
                continue;
            }
            let text = rest.trim().to_owned();
            for start in timestamps {
                lines.push(LyricLine {
                    start,
                    end: None,
                    text: text.clone(),
                });
            }
        }
        lines.sort_by_key(|line| line.start);
        lines
    }

    async fn fetch_lrclib(&self, track: &Track) -> Option<Lyrics> {
        let artist = track
            .artists
            .first()
            .map(|a| a.name.as_str())
            .unwrap_or("");
        let mut params = vec![
            ("track_name", track.title.clone()),
            ("artist_name", artist.to_owned()),
        ];
        if let Some(album) = &track.album {
            params.push(("album_name", album.title.clone()));
        }
        if let Some(dur) = track.duration {
            params.push(("duration", dur.as_secs().to_string()));
        }

        let url = url::Url::parse_with_params("https://lrclib.net/api/get", &params).ok()?;
        let resp = self
            .http
            .get(url)
            .header("User-Agent", "pineapplemusic/0.1.0")
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }

        let payload: LrcLibResponse = resp.json().await.ok()?;
        if let Some(synced) = payload.synced_lyrics.filter(|s| !s.trim().is_empty()) {
            let parsed = Self::parse_lrc(&synced);
            if !parsed.is_empty() {
                return Some(Lyrics {
                    lines: parsed,
                    plain: payload.plain_lyrics,
                    source: "LRCLIB (Synced)".to_owned(),
                    is_synced: true,
                });
            }
        }

        payload
            .plain_lyrics
            .filter(|s| !s.trim().is_empty())
            .map(|plain| Lyrics {
                lines: Vec::new(),
                plain: Some(plain),
                source: "LRCLIB".to_owned(),
                is_synced: false,
            })
    }

    async fn resolve_lyrics(&self, track: &Track) -> Option<Lyrics> {
        if let Some(lrclib) = self.fetch_lrclib(track).await {
            return Some(lrclib);
        }
        let ytm_opt = self.ytm.read().await.clone();
        if let Some(ytm) = ytm_opt {
            if let Ok(Some(ytm_lyrics)) = ytm.lyrics(&track.video_id).await {
                return Some(ytm_lyrics);
            }
        }
        None
    }
}

fn parse_lrc_timestamp(tag: &str) -> Option<Duration> {
    let (min_str, sec_str) = tag.split_once(':')?;
    let mins: u64 = min_str.trim().parse().ok()?;
    let secs: f64 = sec_str.trim().parse().ok()?;
    if !secs.is_finite() || secs < 0.0 {
        return None;
    }
    Some(Duration::from_secs_f64(mins as f64 * 60.0 + secs))
}

#[async_trait]
impl Plugin for LyricsPlugin {
    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            id: "lyrics",
            name: "Synced Lyrics",
            description: "Fetches time-synced lyrics from LRCLIB with YouTube Music fallback.",
            category: PluginCategory::Content,
            default_enabled: true,
        }
    }

    async fn on_event(&self, event: &PluginEvent, ctx: &PluginContext) {
        if let PluginEvent::TrackChanged(track) = event {
            if let Some(lyrics) = self.resolve_lyrics(track).await {
                debug!(
                    video_id = %track.video_id,
                    synced = lyrics.is_synced,
                    source = %lyrics.source,
                    "resolved lyrics"
                );
                ctx.send_command(PluginCommand::UpdateLyrics {
                    video_id: track.video_id.clone(),
                    lyrics,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_tag_lrc_in_chronological_order() {
        let lrc = "\
[ar:YOASOBI]
[00:10.50]First line
[00:20.00][01:02.250]Chorus line
";
        let lines = LyricsPlugin::parse_lrc(lrc);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].text, "First line");
        assert_eq!(lines[0].start, Duration::from_millis(10_500));
        assert_eq!(lines[1].text, "Chorus line");
        assert_eq!(lines[1].start, Duration::from_secs(20));
        assert_eq!(lines[2].text, "Chorus line");
        assert_eq!(lines[2].start, Duration::from_millis(62_250));
    }
}
