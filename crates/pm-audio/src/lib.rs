//! Native Rust audio playback and DSP engine for `pineapplemusic`.

pub mod dsp;
pub mod stream_buffer;

use std::fs::File;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc as std_mpsc};
use std::thread;
use std::time::Duration;

use pm_core::{AudioConfig, PlaybackStatus};
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use thiserror::Error;
use tokio::sync::mpsc;
use tracing::{error, warn};

use crate::dsp::{PearDspSource, SharedDspParams};
use crate::stream_buffer::{ProgressiveAudioReader, StreamHandle};

/// Errors emitted by the native audio engine.
#[derive(Debug, Error)]
pub enum AudioError {
    #[error("audio worker channel disconnected")]
    WorkerDisconnected,
    #[error("failed to open audio output device: {0}")]
    Device(String),
    #[error("failed to decode audio stream: {0}")]
    Decode(String),
}

/// High-level lifecycle events emitted by [`AudioEngine`] to the UI and plugin host.
#[derive(Debug, Clone)]
pub enum AudioEvent {
    Loading,
    Started { duration: Option<Duration> },
    Paused,
    Resumed,
    Stopped,
    TrackEnded,
    Error(String),
}

enum WorkerCommand {
    PlayHttp {
        runtime: tokio::runtime::Handle,
        client: reqwest::Client,
        url: String,
        user_agent: Option<String>,
        mime_type: Option<String>,
        content_length: Option<u64>,
        duration_hint: Option<Duration>,
        initial_bytes: Vec<u8>,
        initial_response: Option<reqwest::Response>,
    },
    PlayFile {
        path: PathBuf,
        duration_hint: Option<Duration>,
    },
    AttachDecoded {
        generation: u64,
        source: Box<dyn Source + Send>,
        duration: Option<Duration>,
    },
    DecodeFailed {
        generation: u64,
        message: String,
    },
    Pause,
    Resume,
    TogglePlayPause,
    Stop,
    Seek(Duration),
    RefreshVolume,
    Shutdown,
}

struct SharedState {
    status: Mutex<PlaybackStatus>,
    duration_ms: AtomicU64,
    generation: AtomicU64,
    volume_bits: std::sync::atomic::AtomicU32,
    muted: AtomicBool,
    active_player: Mutex<Option<Arc<Player>>>,
}

/// Thread-safe handle to the background audio playback worker.
#[derive(Clone)]
pub struct AudioEngine {
    tx: std_mpsc::Sender<WorkerCommand>,
    dsp: Arc<SharedDspParams>,
    shared: Arc<SharedState>,
}

impl AudioEngine {
    /// Spawns the audio worker thread and returns `(AudioEngine, AudioEvent receiver)`.
    pub fn spawn(initial_config: &AudioConfig) -> (Self, mpsc::UnboundedReceiver<AudioEvent>) {
        let (cmd_tx, cmd_rx) = std_mpsc::channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();

        let dsp = Arc::new(SharedDspParams::new(initial_config));
        let shared = Arc::new(SharedState {
            status: Mutex::new(PlaybackStatus::Stopped),
            duration_ms: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            volume_bits: std::sync::atomic::AtomicU32::new(initial_config.volume.to_bits()),
            muted: AtomicBool::new(initial_config.muted),
            active_player: Mutex::new(None),
        });

        let worker_tx = cmd_tx.clone();
        let worker_dsp = dsp.clone();
        let worker_shared = shared.clone();
        thread::Builder::new()
            .name("pm-audio-worker".to_owned())
            .spawn(move || worker_loop(cmd_rx, worker_tx, event_tx, worker_dsp, worker_shared))
            .expect("failed to spawn pm-audio worker thread");

        (
            Self {
                tx: cmd_tx,
                dsp,
                shared,
            },
            event_rx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn play_http(
        &self,
        runtime: tokio::runtime::Handle,
        client: reqwest::Client,
        url: String,
        user_agent: Option<String>,
        mime_type: Option<String>,
        content_length: Option<u64>,
        duration_hint: Option<Duration>,
        initial_bytes: Vec<u8>,
        initial_response: Option<reqwest::Response>,
    ) -> Result<(), AudioError> {
        self.tx
            .send(WorkerCommand::PlayHttp {
                runtime,
                client,
                url,
                user_agent,
                mime_type,
                content_length,
                duration_hint,
                initial_bytes,
                initial_response,
            })
            .map_err(|_| AudioError::WorkerDisconnected)
    }

    pub fn play_file(&self, path: PathBuf, duration_hint: Option<Duration>) -> Result<(), AudioError> {
        self.tx
            .send(WorkerCommand::PlayFile { path, duration_hint })
            .map_err(|_| AudioError::WorkerDisconnected)
    }

    pub fn pause(&self) {
        let _ = self.tx.send(WorkerCommand::Pause);
    }

    pub fn resume(&self) {
        let _ = self.tx.send(WorkerCommand::Resume);
    }

    pub fn toggle_play_pause(&self) {
        let _ = self.tx.send(WorkerCommand::TogglePlayPause);
    }

    pub fn stop(&self) {
        let _ = self.tx.send(WorkerCommand::Stop);
    }

    pub fn seek(&self, position: Duration) {
        let _ = self.tx.send(WorkerCommand::Seek(position));
    }

    pub fn set_volume(&self, volume: f32) {
        let clamped = volume.clamp(0.0, 1.5);
        self.shared
            .volume_bits
            .store(clamped.to_bits(), Ordering::Relaxed);
        let _ = self.tx.send(WorkerCommand::RefreshVolume);
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Relaxed);
        let _ = self.tx.send(WorkerCommand::RefreshVolume);
    }

    pub fn apply_config(&self, config: &AudioConfig) {
        self.dsp.update_from_config(config);
        self.set_volume(config.volume);
        self.set_muted(config.muted);
    }

    pub fn status(&self) -> PlaybackStatus {
        *self.shared.status.lock().unwrap()
    }

    pub fn position(&self) -> Duration {
        self.shared
            .active_player
            .lock()
            .unwrap()
            .as_ref()
            .map(|p| p.get_pos())
            .unwrap_or(Duration::ZERO)
    }

    pub fn duration(&self) -> Option<Duration> {
        let ms = self.shared.duration_ms.load(Ordering::Relaxed);
        if ms == 0 {
            None
        } else {
            Some(Duration::from_millis(ms))
        }
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.shared.volume_bits.load(Ordering::Relaxed))
    }

    pub fn is_muted(&self) -> bool {
        self.shared.muted.load(Ordering::Relaxed)
    }

    pub fn spectrum(&self) -> [f32; 16] {
        self.dsp.spectrum()
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        let _ = self.tx.send(WorkerCommand::Shutdown);
    }
}

fn effective_volume(shared: &SharedState) -> f32 {
    if shared.muted.load(Ordering::Relaxed) {
        0.0
    } else {
        f32::from_bits(shared.volume_bits.load(Ordering::Relaxed))
    }
}

fn set_status(shared: &SharedState, status: PlaybackStatus) {
    *shared.status.lock().unwrap() = status;
}

fn reset_active_track(
    active_stream: &mut Option<Arc<StreamHandle>>,
    shared: &SharedState,
    dsp: &SharedDspParams,
    has_active_track: &mut bool,
) -> u64 {
    if let Some(stream) = active_stream.take() {
        stream.cancel();
    }
    if let Some(player) = shared.active_player.lock().unwrap().take() {
        player.stop();
    }
    *has_active_track = false;
    shared.duration_ms.store(0, Ordering::Relaxed);
    dsp.clear_spectrum();
    shared.generation.fetch_add(1, Ordering::SeqCst) + 1
}

fn container_hint_from_mime(mime: Option<&str>) -> Option<&'static str> {
    let mime = mime?.to_ascii_lowercase();
    if mime.contains("mp4") || mime.contains("m4a") {
        Some("mp4")
    } else if mime.contains("mpeg") || mime.contains("mp3") {
        Some("mp3")
    } else if mime.contains("flac") {
        Some("flac")
    } else if mime.contains("ogg") || mime.contains("vorbis") {
        Some("ogg")
    } else if mime.contains("wav") {
        Some("wav")
    } else {
        None
    }
}

fn ensure_sink(sink_slot: &mut Option<MixerDeviceSink>) -> Result<&MixerDeviceSink, AudioError> {
    if sink_slot.is_none() {
        let mut sink = DeviceSinkBuilder::open_default_sink()
            .map_err(|e| AudioError::Device(e.to_string()))?;
        sink.log_on_drop(false);
        *sink_slot = Some(sink);
    }
    Ok(sink_slot.as_ref().expect("sink initialized"))
}

fn worker_loop(
    rx: std_mpsc::Receiver<WorkerCommand>,
    tx: std_mpsc::Sender<WorkerCommand>,
    event_tx: mpsc::UnboundedSender<AudioEvent>,
    dsp: Arc<SharedDspParams>,
    shared: Arc<SharedState>,
) {
    let mut sink: Option<MixerDeviceSink> = None;
    let mut active_stream: Option<Arc<StreamHandle>> = None;
    let mut has_active_track = false;

    loop {
        match rx.recv_timeout(Duration::from_millis(120)) {
            Ok(cmd) => match cmd {
                WorkerCommand::Shutdown => {
                    reset_active_track(&mut active_stream, &shared, &dsp, &mut has_active_track);
                    break;
                }
                WorkerCommand::PlayHttp {
                    runtime,
                    client,
                    url,
                    user_agent,
                    mime_type,
                    content_length,
                    duration_hint,
                    initial_bytes,
                    initial_response,
                } => {
                    let generation = reset_active_track(
                        &mut active_stream,
                        &shared,
                        &dsp,
                        &mut has_active_track,
                    );
                    set_status(&shared, PlaybackStatus::Loading);
                    let _ = event_tx.send(AudioEvent::Loading);

                    let (reader, handle) = ProgressiveAudioReader::spawn_http(
                        &runtime,
                        client,
                        url,
                        user_agent,
                        content_length,
                        initial_bytes,
                        initial_response,
                    );
                    active_stream = Some(handle.clone());

                    let decode_tx = tx.clone();
                    let hint = container_hint_from_mime(mime_type.as_deref());
                    runtime.spawn_blocking(move || {
                        if let Err(message) = handle.wait_for_initial_data() {
                            let _ = decode_tx.send(WorkerCommand::DecodeFailed {
                                generation,
                                message,
                            });
                            return;
                        }

                        // Leave `is_seekable` false on HTTP streams so `isomp4` starts playback after
                        // parsing leading header atoms instead of blocking until the entire song downloads.
                        let mut builder = Decoder::builder().with_data(reader);
                        if let Some(ext) = hint {
                            builder = builder.with_hint(ext);
                        }
                        match builder.build() {
                            Ok(decoded) => {
                                let duration = decoded.total_duration().or(duration_hint);
                                let _ = decode_tx.send(WorkerCommand::AttachDecoded {
                                    generation,
                                    source: Box::new(decoded),
                                    duration,
                                });
                            }
                            Err(err) => {
                                let _ = decode_tx.send(WorkerCommand::DecodeFailed {
                                    generation,
                                    message: err.to_string(),
                                });
                            }
                        }
                    });
                }
                WorkerCommand::PlayFile { path, duration_hint } => {
                    let generation = reset_active_track(
                        &mut active_stream,
                        &shared,
                        &dsp,
                        &mut has_active_track,
                    );
                    set_status(&shared, PlaybackStatus::Loading);
                    let _ = event_tx.send(AudioEvent::Loading);

                    let decode_result = File::open(&path)
                        .map_err(|e| e.to_string())
                        .and_then(|file| Decoder::try_from(file).map_err(|e| e.to_string()));
                    match decode_result {
                        Ok(decoded) => {
                            let duration = decoded.total_duration().or(duration_hint);
                            let _ = tx.send(WorkerCommand::AttachDecoded {
                                generation,
                                source: Box::new(decoded),
                                duration,
                            });
                        }
                        Err(msg) => {
                            error!(%msg, "failed to open or decode local audio file");
                            set_status(&shared, PlaybackStatus::Stopped);
                            let _ = event_tx.send(AudioEvent::Error(msg));
                        }
                    }
                }
                WorkerCommand::AttachDecoded {
                    generation,
                    source,
                    duration,
                } => {
                    if generation != shared.generation.load(Ordering::SeqCst) {
                        continue;
                    }
                    start_decoded_source(
                        source,
                        duration,
                        &mut sink,
                        &dsp,
                        &shared,
                        &event_tx,
                        &mut has_active_track,
                    );
                }
                WorkerCommand::DecodeFailed { generation, message } => {
                    if generation != shared.generation.load(Ordering::SeqCst) {
                        continue;
                    }
                    error!(%message, "failed to decode HTTP audio stream");
                    set_status(&shared, PlaybackStatus::Stopped);
                    dsp.clear_spectrum();
                    let _ = event_tx.send(AudioEvent::Error(message));
                }
                WorkerCommand::Pause => {
                    if let Some(player) = shared.active_player.lock().unwrap().as_ref() {
                        player.pause();
                        set_status(&shared, PlaybackStatus::Paused);
                        dsp.clear_spectrum();
                        let _ = event_tx.send(AudioEvent::Paused);
                    }
                }
                WorkerCommand::Resume => {
                    if let Some(player) = shared.active_player.lock().unwrap().as_ref() {
                        player.play();
                        set_status(&shared, PlaybackStatus::Playing);
                        let _ = event_tx.send(AudioEvent::Resumed);
                    }
                }
                WorkerCommand::TogglePlayPause => {
                    let player_opt = shared.active_player.lock().unwrap().clone();
                    if let Some(player) = player_opt {
                        if player.is_paused() {
                            player.play();
                            set_status(&shared, PlaybackStatus::Playing);
                            let _ = event_tx.send(AudioEvent::Resumed);
                        } else {
                            player.pause();
                            set_status(&shared, PlaybackStatus::Paused);
                            dsp.clear_spectrum();
                            let _ = event_tx.send(AudioEvent::Paused);
                        }
                    }
                }
                WorkerCommand::Stop => {
                    reset_active_track(&mut active_stream, &shared, &dsp, &mut has_active_track);
                    set_status(&shared, PlaybackStatus::Stopped);
                    let _ = event_tx.send(AudioEvent::Stopped);
                }
                WorkerCommand::Seek(position) => {
                    let player_opt = shared.active_player.lock().unwrap().clone();
                    if let Some(player) = player_opt {
                        if let Err(err) = player.try_seek(position) {
                            warn!(?position, %err, "seek unsupported or failed");
                        }
                    }
                }
                WorkerCommand::RefreshVolume => {
                    let player_opt = shared.active_player.lock().unwrap().clone();
                    if let Some(player) = player_opt {
                        player.set_volume(effective_volume(&shared));
                    }
                }
            },
            Err(std_mpsc::RecvTimeoutError::Timeout) => {
                if has_active_track {
                    let is_empty = shared
                        .active_player
                        .lock()
                        .unwrap()
                        .as_ref()
                        .map(|p| p.empty())
                        .unwrap_or(false);
                    if is_empty {
                        has_active_track = false;
                        *shared.active_player.lock().unwrap() = None;
                        set_status(&shared, PlaybackStatus::Stopped);
                        dsp.clear_spectrum();
                        let stream_err = active_stream.take().and_then(|s| s.error());
                        if let Some(err) = stream_err {
                            error!(%err, "HTTP audio stream ended prematurely");
                            let _ = event_tx.send(AudioEvent::Error(err));
                        } else {
                            let _ = event_tx.send(AudioEvent::TrackEnded);
                        }
                    }
                }
            }
            Err(std_mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

struct BoxedSource(Box<dyn Source + Send>);

impl Iterator for BoxedSource {
    type Item = rodio::Sample;
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next()
    }
}

impl Source for BoxedSource {
    fn current_span_len(&self) -> Option<usize> {
        self.0.current_span_len()
    }
    fn channels(&self) -> rodio::ChannelCount {
        self.0.channels()
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        self.0.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.0.total_duration()
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.0.try_seek(pos)
    }
}

fn start_decoded_source(
    decoded: Box<dyn Source + Send>,
    duration: Option<Duration>,
    sink: &mut Option<MixerDeviceSink>,
    dsp: &Arc<SharedDspParams>,
    shared: &Arc<SharedState>,
    event_tx: &mpsc::UnboundedSender<AudioEvent>,
    has_active_track: &mut bool,
) {
    shared.duration_ms.store(
        duration.map(|d| d.as_millis() as u64).unwrap_or(0),
        Ordering::Relaxed,
    );

    let output = match ensure_sink(sink) {
        Ok(s) => s,
        Err(err) => {
            set_status(shared, PlaybackStatus::Stopped);
            let _ = event_tx.send(AudioEvent::Error(err.to_string()));
            return;
        }
    };

    let player = Arc::new(Player::connect_new(output.mixer()));
    player.set_volume(effective_volume(shared));

    let dsp_source = PearDspSource::new(BoxedSource(decoded), dsp.clone());
    let crossfade_ms = dsp.crossfade_ms();
    if crossfade_ms > 0 {
        player.append(dsp_source.fade_in(Duration::from_millis(crossfade_ms as u64)));
    } else {
        player.append(dsp_source);
    }

    *shared.active_player.lock().unwrap() = Some(player);
    *has_active_track = true;
    set_status(shared, PlaybackStatus::Playing);
    let _ = event_tx.send(AudioEvent::Started { duration });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_updates_config_and_volume_without_panicking() {
        let mut cfg = AudioConfig::default();
        let (engine, _rx) = AudioEngine::spawn(&cfg);
        assert_eq!(engine.status(), PlaybackStatus::Stopped);

        cfg.eq_enabled = true;
        cfg.eq_gains_db[2] = 6.0;
        cfg.volume = 0.5;
        cfg.muted = true;
        engine.apply_config(&cfg);

        assert!((engine.volume() - 0.5).abs() < f32::EPSILON);
        assert!(engine.is_muted());
    }
}
