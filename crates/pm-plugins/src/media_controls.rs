//! OS media keys, lock-screen metadata, and Windows SMTC integration via `souvlaki`.

use std::ffi::c_void;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use async_trait::async_trait;
use pm_core::{
    PlaybackStatus, Plugin, PluginCategory, PluginCommand, PluginContext, PluginEvent,
    PluginMetadata, Track,
};
use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
};
use tracing::{debug, warn};

enum SmtcCommand {
    Attach {
        hwnd: Option<isize>,
        ctx: PluginContext,
    },
    SetTrack(Track),
    SetPlayback {
        status: PlaybackStatus,
        position: Duration,
    },
    Detach,
}

/// Integrates native Windows SMTC / Linux MPRIS / macOS Now Playing controls.
pub struct MediaControlsPlugin {
    tx: mpsc::Sender<SmtcCommand>,
    hwnd: Arc<Mutex<Option<isize>>>,
    last_ctx: Arc<Mutex<Option<PluginContext>>>,
    last_track: Arc<Mutex<Option<Track>>>,
    last_status: Arc<Mutex<PlaybackStatus>>,
    last_position: Arc<Mutex<Duration>>,
}

impl MediaControlsPlugin {
    pub fn new(initial_hwnd: Option<isize>) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("pm-smtc-worker".to_owned())
            .spawn(move || smtc_worker(rx))
            .expect("failed to spawn pm-smtc worker");

        Self {
            tx,
            hwnd: Arc::new(Mutex::new(initial_hwnd)),
            last_ctx: Arc::new(Mutex::new(None)),
            last_track: Arc::new(Mutex::new(None)),
            last_status: Arc::new(Mutex::new(PlaybackStatus::Stopped)),
            last_position: Arc::new(Mutex::new(Duration::ZERO)),
        }
    }

    /// Registers the native window handle once the GPUI window has been created.
    pub fn set_window_hwnd(&self, hwnd: isize) {
        *self.hwnd.lock().unwrap() = Some(hwnd);
        let ctx_opt = self.last_ctx.lock().unwrap().clone();
        if let Some(ctx) = ctx_opt {
            let _ = self.tx.send(SmtcCommand::Attach {
                hwnd: Some(hwnd),
                ctx,
            });
            if let Some(track) = self.last_track.lock().unwrap().clone() {
                let _ = self.tx.send(SmtcCommand::SetTrack(track));
            }
        }
    }
}

impl Default for MediaControlsPlugin {
    fn default() -> Self {
        Self::new(None)
    }
}

#[async_trait]
impl Plugin for MediaControlsPlugin {
    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            id: "media_controls",
            name: "OS Media Controls",
            description: "Integrates hardware media keys and Windows SMTC / lock-screen now-playing info.",
            category: PluginCategory::Integration,
            default_enabled: true,
        }
    }

    async fn on_load(&self, ctx: &PluginContext) {
        *self.last_ctx.lock().unwrap() = Some(ctx.clone());
        let hwnd = *self.hwnd.lock().unwrap();
        let _ = self.tx.send(SmtcCommand::Attach {
            hwnd,
            ctx: ctx.clone(),
        });
    }

    async fn on_event(&self, event: &PluginEvent, _ctx: &PluginContext) {
        match event {
            PluginEvent::TrackChanged(track) => {
                *self.last_track.lock().unwrap() = Some(track.clone());
                let _ = self.tx.send(SmtcCommand::SetTrack(track.clone()));
            }
            PluginEvent::PlaybackChanged(status) => {
                *self.last_status.lock().unwrap() = *status;
                let pos = *self.last_position.lock().unwrap();
                let _ = self.tx.send(SmtcCommand::SetPlayback {
                    status: *status,
                    position: pos,
                });
            }
            PluginEvent::PositionTick { position, .. } => {
                *self.last_position.lock().unwrap() = *position;
            }
            _ => {}
        }
    }

    async fn on_unload(&self) {
        *self.last_ctx.lock().unwrap() = None;
        let _ = self.tx.send(SmtcCommand::Detach);
    }
}

fn smtc_worker(rx: mpsc::Receiver<SmtcCommand>) {
    let mut controls: Option<MediaControls> = None;

    while let Ok(cmd) = rx.recv() {
        match cmd {
            SmtcCommand::Attach { hwnd, ctx } => {
                #[cfg(target_os = "windows")]
                let Some(raw_hwnd) = hwnd else {
                    debug!("deferring Windows SMTC attachment until HWND is available");
                    continue;
                };
                #[cfg(not(target_os = "windows"))]
                let raw_hwnd = hwnd.unwrap_or(0);

                let config = PlatformConfig {
                    display_name: "Pineapple Music",
                    dbus_name: "io.pineapplemusic.player",
                    hwnd: if cfg!(target_os = "windows") {
                        Some(raw_hwnd as *mut c_void)
                    } else {
                        None
                    },
                };

                match MediaControls::new(config) {
                    Ok(mut ctrl) => {
                        let event_ctx = ctx.clone();
                        if let Err(err) = ctrl.attach(move |ev| match ev {
                            MediaControlEvent::Play
                            | MediaControlEvent::Pause
                            | MediaControlEvent::Toggle => {
                                event_ctx.send_command(PluginCommand::TogglePlayPause);
                            }
                            MediaControlEvent::Next => {
                                event_ctx.send_command(PluginCommand::NextTrack);
                            }
                            MediaControlEvent::Previous => {
                                event_ctx.send_command(PluginCommand::PrevTrack);
                            }
                            MediaControlEvent::SetPosition(MediaPosition(pos)) => {
                                event_ctx.send_command(PluginCommand::SeekTo(pos));
                            }
                            _ => {}
                        }) {
                            warn!(%err, "failed to attach OS media controls handler");
                        } else {
                            controls = Some(ctrl);
                        }
                    }
                    Err(err) => {
                        warn!(%err, "failed to initialize OS media controls");
                    }
                }
            }
            SmtcCommand::SetTrack(track) => {
                if let Some(ctrl) = controls.as_mut() {
                    let artists = track.artists_display();
                    let album = track.album.as_ref().map(|a| a.title.as_str());
                    let cover = track.best_thumbnail().map(|t| t.url.as_str());
                    let meta = MediaMetadata {
                        title: Some(track.title.as_str()),
                        artist: Some(artists.as_str()),
                        album,
                        cover_url: cover,
                        duration: track.duration,
                    };
                    if let Err(err) = ctrl.set_metadata(meta) {
                        debug!(%err, "failed to update SMTC metadata");
                    }
                }
            }
            SmtcCommand::SetPlayback { status, position } => {
                if let Some(ctrl) = controls.as_mut() {
                    let playback = match status {
                        PlaybackStatus::Playing => MediaPlayback::Playing {
                            progress: Some(MediaPosition(position)),
                        },
                        PlaybackStatus::Paused => MediaPlayback::Paused {
                            progress: Some(MediaPosition(position)),
                        },
                        PlaybackStatus::Stopped | PlaybackStatus::Loading => MediaPlayback::Stopped,
                    };
                    if let Err(err) = ctrl.set_playback(playback) {
                        debug!(%err, "failed to update SMTC playback state");
                    }
                }
            }
            SmtcCommand::Detach => {
                controls = None;
            }
        }
    }
}
