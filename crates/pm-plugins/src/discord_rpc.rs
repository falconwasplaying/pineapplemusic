//! Discord Rich Presence plugin using Discord's local IPC pipe.

use std::io::Write;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use pm_core::{
    PlaybackStatus, Plugin, PluginCategory, PluginContext, PluginEvent, PluginMetadata, Track,
};
use serde_json::json;
use tokio::sync::Mutex;
use tracing::debug;

/// Default YouTube Music application ID used by Pear Desktop / community clients when unspecified.
const DEFAULT_DISCORD_APP_ID: &str = "1177087586651078677";

#[derive(Default)]
struct RpcState {
    track: Option<Track>,
    status: PlaybackStatus,
    position: Duration,
    connected: bool,
}

/// Broadcasts the current track as a "Listening" Discord Rich Presence activity.
pub struct DiscordRpcPlugin {
    state: Mutex<RpcState>,
}

impl DiscordRpcPlugin {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(RpcState::default()),
        }
    }

    /// Encodes a Discord IPC packet (`[opcode: u32 LE][len: u32 LE][json bytes]`).
    pub fn encode_ipc_frame(opcode: u32, payload: &serde_json::Value) -> Vec<u8> {
        let body = serde_json::to_vec(payload).unwrap_or_default();
        let mut frame = Vec::with_capacity(8 + body.len());
        frame.extend_from_slice(&opcode.to_le_bytes());
        frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
        frame.extend_from_slice(&body);
        frame
    }

    /// Builds the `SET_ACTIVITY` JSON payload for a track and playback position.
    pub fn build_activity_payload(
        track: &Track,
        status: PlaybackStatus,
        position: Duration,
        now_epoch_secs: u64,
    ) -> serde_json::Value {
        let pid = std::process::id();
        if status != PlaybackStatus::Playing {
            return json!({
                "cmd": "SET_ACTIVITY",
                "args": {
                    "pid": pid,
                    "activity": serde_json::Value::Null,
                },
                "nonce": format!("pm-{now_epoch_secs}")
            });
        }

        let start = now_epoch_secs.saturating_sub(position.as_secs());
        let mut timestamps = json!({ "start": start });
        if let Some(dur) = track.duration {
            timestamps["end"] = json!(start + dur.as_secs());
        }

        let mut assets = serde_json::Map::new();
        if let Some(thumb) = track.best_thumbnail() {
            assets.insert("large_image".to_owned(), json!(thumb.url));
        }
        if let Some(album) = &track.album {
            assets.insert("large_text".to_owned(), json!(album.title));
        }

        json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": pid,
                "activity": {
                    "type": 2,
                    "details": track.title,
                    "state": track.artists_display(),
                    "timestamps": timestamps,
                    "assets": assets,
                    "buttons": [
                        {
                            "label": "Listen on YouTube Music",
                            "url": format!("https://music.youtube.com/watch?v={}", track.video_id)
                        }
                    ]
                }
            },
            "nonce": format!("pm-{now_epoch_secs}")
        })
    }

    async fn sync_presence(&self, app_id: String, clear: bool) {
        let (track_opt, status, position) = {
            let guard = self.state.lock().await;
            (guard.track.clone(), guard.status, guard.position)
        };

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let payload = match track_opt {
            Some(track) if !clear => Self::build_activity_payload(&track, status, position, now),
            _ => json!({
                "cmd": "SET_ACTIVITY",
                "args": { "pid": std::process::id(), "activity": serde_json::Value::Null },
                "nonce": format!("pm-{now}")
            }),
        };

        let ok = tokio::task::spawn_blocking(move || send_discord_ipc(&app_id, &payload))
            .await
            .unwrap_or(false);

        let mut guard = self.state.lock().await;
        guard.connected = ok;
    }
}

impl Default for DiscordRpcPlugin {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Plugin for DiscordRpcPlugin {
    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            id: "discord_rpc",
            name: "Discord Rich Presence",
            description: "Displays currently playing tracks as a Discord Listening activity.",
            category: PluginCategory::Integration,
            default_enabled: false,
        }
    }

    async fn on_event(&self, event: &PluginEvent, ctx: &PluginContext) {
        let app_id = ctx
            .config()
            .settings
            .get("client_id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_DISCORD_APP_ID)
            .to_owned();

        match event {
            PluginEvent::TrackChanged(track) => {
                {
                    let mut guard = self.state.lock().await;
                    guard.track = Some(track.clone());
                    guard.position = Duration::ZERO;
                }
                self.sync_presence(app_id, false).await;
            }
            PluginEvent::PlaybackChanged(status) => {
                {
                    let mut guard = self.state.lock().await;
                    guard.status = *status;
                }
                self.sync_presence(app_id, *status == PlaybackStatus::Stopped)
                    .await;
            }
            PluginEvent::PositionTick { position, .. } => {
                let mut guard = self.state.lock().await;
                guard.position = *position;
            }
            _ => {}
        }
    }

    async fn on_unload(&self) {
        self.sync_presence(DEFAULT_DISCORD_APP_ID.to_owned(), true)
            .await;
    }
}

fn send_discord_ipc(app_id: &str, activity_payload: &serde_json::Value) -> bool {
    let handshake = DiscordRpcPlugin::encode_ipc_frame(
        0,
        &json!({ "v": 1, "client_id": app_id }),
    );
    let activity = DiscordRpcPlugin::encode_ipc_frame(1, activity_payload);

    for slot in 0..10 {
        let Ok(mut pipe) = open_ipc_pipe(slot) else {
            continue;
        };
        if pipe.write_all(&handshake).is_ok() && pipe.write_all(&activity).is_ok() {
            return true;
        }
    }
    debug!("Discord IPC pipe unavailable; skipping Rich Presence update");
    false
}

#[cfg(target_os = "windows")]
fn open_ipc_pipe(slot: u8) -> std::io::Result<std::fs::File> {
    let path = format!(r"\\.\pipe\discord-ipc-{slot}");
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
}

#[cfg(not(target_os = "windows"))]
fn open_ipc_pipe(slot: u8) -> std::io::Result<std::os::unix::net::UnixStream> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .or_else(|| std::env::var_os("TMPDIR"))
        .unwrap_or_else(|| "/tmp".into());
    let path = std::path::PathBuf::from(base).join(format!("discord-ipc-{slot}"));
    std::os::unix::net::UnixStream::connect(path)
}

#[cfg(test)]
mod tests {
    use pm_core::ArtistRef;

    use super::*;

    #[test]
    fn encodes_valid_discord_ipc_frame_header() {
        let payload = json!({"v": 1});
        let frame = DiscordRpcPlugin::encode_ipc_frame(0, &payload);
        assert_eq!(&frame[..4], &0_u32.to_le_bytes());
        let len = u32::from_le_bytes(frame[4..8].try_into().unwrap()) as usize;
        assert_eq!(frame.len(), 8 + len);
    }

    #[test]
    fn builds_listening_activity_with_timestamps_when_playing() {
        let track = Track {
            video_id: "vid123".to_owned(),
            title: "Idol".to_owned(),
            artists: vec![ArtistRef {
                id: None,
                name: "YOASOBI".to_owned(),
            }],
            album: None,
            duration: Some(Duration::from_secs(213)),
            thumbnails: Vec::new(),
            is_explicit: false,
        };
        let payload = DiscordRpcPlugin::build_activity_payload(
            &track,
            PlaybackStatus::Playing,
            Duration::from_secs(10),
            1000,
        );
        assert_eq!(payload["args"]["activity"]["type"], 2);
        assert_eq!(payload["args"]["activity"]["details"], "Idol");
        assert_eq!(payload["args"]["activity"]["timestamps"]["start"], 990);
        assert_eq!(payload["args"]["activity"]["timestamps"]["end"], 1203);
    }
}
