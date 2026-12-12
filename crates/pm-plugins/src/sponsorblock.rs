//! SponsorBlock segment lookup and automatic playback skipping.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use pm_core::{Plugin, PluginCategory, PluginCommand, PluginContext, PluginEvent, PluginMetadata};
use serde::Deserialize;
use tokio::sync::RwLock;
use tracing::debug;

const DEFAULT_CATEGORIES: &[&str] = &[
    "sponsor",
    "selfpromo",
    "interaction",
    "intro",
    "outro",
    "music_offtopic",
];

/// Time range returned by the SponsorBlock API to skip automatically.
#[derive(Debug, Clone, PartialEq)]
pub struct SkipSegment {
    pub uuid: String,
    pub category: String,
    pub start: Duration,
    pub end: Duration,
}

#[derive(Debug, Deserialize)]
struct ApiSegment {
    #[serde(rename = "UUID")]
    uuid: String,
    category: String,
    segment: [f64; 2],
}

#[derive(Default)]
struct SponsorState {
    video_id: Option<String>,
    segments: Vec<SkipSegment>,
    skipped_uuids: HashSet<String>,
    last_skip_at: Option<Instant>,
}

/// Automatically skips non-music SponsorBlock segments (intros, outros, sponsors).
pub struct SponsorBlockPlugin {
    http: reqwest::Client,
    state: RwLock<SponsorState>,
}

impl SponsorBlockPlugin {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .build()
            .unwrap_or_default();
        Self {
            http,
            state: RwLock::new(SponsorState::default()),
        }
    }

    pub fn parse_api_response(json_str: &str) -> Vec<SkipSegment> {
        let Ok(raw) = serde_json::from_str::<Vec<ApiSegment>>(json_str) else {
            return Vec::new();
        };
        raw.into_iter()
            .filter_map(|item| {
                let [start_s, end_s] = item.segment;
                if !start_s.is_finite() || !end_s.is_finite() || end_s <= start_s || start_s < 0.0
                {
                    return None;
                }
                Some(SkipSegment {
                    uuid: item.uuid,
                    category: item.category,
                    start: Duration::from_secs_f64(start_s),
                    end: Duration::from_secs_f64(end_s),
                })
            })
            .collect()
    }

    /// Returns the destination timestamp if `position` falls inside an unskipped segment.
    pub fn find_skip_target(
        segments: &[SkipSegment],
        skipped: &HashSet<String>,
        position: Duration,
    ) -> Option<(String, Duration)> {
        for seg in segments {
            if skipped.contains(&seg.uuid) {
                continue;
            }
            if position >= seg.start && position + Duration::from_millis(250) < seg.end {
                return Some((seg.uuid.clone(), seg.end));
            }
        }
        None
    }

    async fn load_segments_for(&self, video_id: &str) {
        {
            let mut guard = self.state.write().await;
            guard.video_id = Some(video_id.to_owned());
            guard.segments.clear();
            guard.skipped_uuids.clear();
            guard.last_skip_at = None;
        }

        let categories_json = serde_json::to_string(DEFAULT_CATEGORIES).unwrap_or_default();
        let Ok(url) = url::Url::parse_with_params(
            "https://sponsor.ajay.app/api/skipSegments",
            &[
                ("videoID", video_id),
                ("categories", categories_json.as_str()),
            ],
        ) else {
            return;
        };

        let Ok(resp) = self.http.get(url).send().await else {
            return;
        };
        if !resp.status().is_success() {
            return;
        }
        let Ok(body) = resp.text().await else {
            return;
        };
        let parsed = Self::parse_api_response(&body);
        debug!(video_id, count = parsed.len(), "loaded SponsorBlock segments");

        let mut guard = self.state.write().await;
        if guard.video_id.as_deref() == Some(video_id) {
            guard.segments = parsed;
        }
    }
}

impl Default for SponsorBlockPlugin {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Plugin for SponsorBlockPlugin {
    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            id: "sponsorblock",
            name: "SponsorBlock",
            description: "Automatically skips non-music intros, outros, and sponsor segments.",
            category: PluginCategory::Playback,
            default_enabled: true,
        }
    }

    async fn on_event(&self, event: &PluginEvent, ctx: &PluginContext) {
        match event {
            PluginEvent::TrackChanged(track) => {
                self.load_segments_for(&track.video_id).await;
            }
            PluginEvent::PositionTick { position, .. } => {
                let mut guard = self.state.write().await;
                if let Some(last) = guard.last_skip_at {
                    if last.elapsed() < Duration::from_secs(2) {
                        return;
                    }
                }
                if let Some((uuid, target)) =
                    Self::find_skip_target(&guard.segments, &guard.skipped_uuids, *position)
                {
                    guard.skipped_uuids.insert(uuid);
                    guard.last_skip_at = Some(Instant::now());
                    ctx.send_command(PluginCommand::SeekTo(target));
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sponsorblock_segments_and_finds_skip_target() {
        let payload = r#"[
            {"UUID":"u1","category":"intro","segment":[0.0,15.5]},
            {"UUID":"u2","category":"outro","segment":[180.0,195.0]}
        ]"#;
        let segments = SponsorBlockPlugin::parse_api_response(payload);
        assert_eq!(segments.len(), 2);

        let mut skipped = HashSet::new();
        let hit =
            SponsorBlockPlugin::find_skip_target(&segments, &skipped, Duration::from_secs(5));
        assert_eq!(
            hit,
            Some(("u1".to_owned(), Duration::from_secs_f64(15.5)))
        );

        skipped.insert("u1".to_owned());
        assert_eq!(
            SponsorBlockPlugin::find_skip_target(&segments, &skipped, Duration::from_secs(5)),
            None
        );
    }
}
