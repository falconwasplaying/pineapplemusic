//! ListenBrainz-compatible scrobbler plugin.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use pm_core::{Plugin, PluginCategory, PluginContext, PluginEvent, PluginMetadata, Track};
use serde_json::json;
use tokio::sync::Mutex;
use tracing::{debug, warn};

#[derive(Default)]
struct ScrobbleState {
    track: Option<Track>,
    started_at_secs: u64,
    scrobbled: bool,
}

/// Submits listens to ListenBrainz once a track reaches 50% duration or 4 minutes.
pub struct ScrobblerPlugin {
    http: reqwest::Client,
    state: Mutex<ScrobbleState>,
}

impl ScrobblerPlugin {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .build()
            .unwrap_or_default();
        Self {
            http,
            state: Mutex::new(ScrobbleState::default()),
        }
    }

    /// Standard scrobble eligibility: at least 30s track length and >= min(50%, 4 minutes) played.
    pub fn should_scrobble(position: Duration, duration: Option<Duration>) -> bool {
        let Some(total) = duration else {
            return position >= Duration::from_secs(120);
        };
        if total < Duration::from_secs(30) {
            return false;
        }
        let threshold = (total / 2).min(Duration::from_secs(240));
        position >= threshold
    }

    async fn submit_listen(&self, token: &str, track: &Track, listened_at: u64) {
        let payload = json!({
            "listen_type": "single",
            "payload": [
                {
                    "listened_at": listened_at,
                    "track_metadata": {
                        "artist_name": track.artists_display(),
                        "track_name": track.title,
                        "release_name": track.album.as_ref().map(|a| a.title.clone()),
                    }
                }
            ]
        });

        match self
            .http
            .post("https://api.listenbrainz.org/1/submit-listens")
            .header("Authorization", format!("Token {token}"))
            .json(&payload)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                debug!(title = %track.title, "submitted ListenBrainz scrobble");
            }
            Ok(resp) => {
                warn!(status = %resp.status(), "ListenBrainz scrobble rejected");
            }
            Err(err) => {
                warn!(%err, "failed to submit ListenBrainz scrobble");
            }
        }
    }
}

impl Default for ScrobblerPlugin {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Plugin for ScrobblerPlugin {
    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            id: "scrobbler",
            name: "ListenBrainz Scrobbler",
            description: "Logs completed plays to ListenBrainz when a user token is configured.",
            category: PluginCategory::Integration,
            default_enabled: false,
        }
    }

    async fn on_event(&self, event: &PluginEvent, ctx: &PluginContext) {
        match event {
            PluginEvent::TrackChanged(track) => {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                let mut guard = self.state.lock().await;
                guard.track = Some(track.clone());
                guard.started_at_secs = now;
                guard.scrobbled = false;
            }
            PluginEvent::PositionTick { position, duration } => {
                let candidate = {
                    let mut guard = self.state.lock().await;
                    if guard.scrobbled {
                        None
                    } else if let Some(track) = guard.track.as_ref() {
                        let effective_dur = (*duration).or(track.duration);
                        if Self::should_scrobble(*position, effective_dur) {
                            let cloned_track = track.clone();
                            guard.scrobbled = true;
                            Some((cloned_track, guard.started_at_secs))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                };

                if let Some((track, listened_at)) = candidate {
                    if let Some(token) = ctx
                        .config()
                        .settings
                        .get("listenbrainz_token")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                    {
                        self.submit_listen(token, &track, listened_at).await;
                    }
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
    fn enforces_scrobble_thresholds() {
        assert!(!ScrobblerPlugin::should_scrobble(
            Duration::from_secs(20),
            Some(Duration::from_secs(25))
        ));
        assert!(!ScrobblerPlugin::should_scrobble(
            Duration::from_secs(60),
            Some(Duration::from_secs(180))
        ));
        assert!(ScrobblerPlugin::should_scrobble(
            Duration::from_secs(90),
            Some(Duration::from_secs(180))
        ));
        assert!(ScrobblerPlugin::should_scrobble(
            Duration::from_secs(240),
            Some(Duration::from_secs(900))
        ));
    }
}
