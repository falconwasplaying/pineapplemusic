//! Core GPUI application controller coordinating YTM, AudioEngine, PluginHost, and views.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, Render, RenderImage, ScrollDelta,
    ScrollEvent, ScrollHandle, Window, WindowBounds, actions, deferred, div, image_cache, point,
    prelude::*, px, size,
};
use pm_audio::{AudioEngine, AudioEvent};
use pm_core::{
    AppConfig, BrowsePage, BrowseTarget, HomeChip, Lyrics, PlaybackSnapshot, PlaybackStatus,
    PluginCommand, PluginEvent, PluginHost, PluginMetadata, QueueState, SearchResults, Thumbnail,
    Track,
};
use pm_plugins::{LyricsPlugin, download_track, find_downloaded_track, list_downloaded_files};
use pm_ytm::{DeviceAndUserCode, OAuth2ClientID, YtmClient};
use tokio::sync::mpsc;
use tracing::{error, info, warn};

use crate::components::{SliderState, TextInput, TextInputEvent};
use crate::image_cache::{
    BoundedImageCache, DEFAULT_IMAGE_CACHE_CAPACITY, optimize_artwork_url,
};
use crate::live_views::{PlaybackBarView, SpectrumView};
use crate::state::{BackendMsg, DetailPage, EQ_PRESETS, NavTab, WatchTab};
use crate::theme::{ThemePalette, next_theme_preset};
use crate::views;
use crate::webview_bridge::{WebViewBridge, WebViewEvent};

actions!(
    pm_app,
    [
        TogglePlayPause,
        NextTrack,
        PrevTrack,
        FocusSearch,
        ToggleMute,
        QuitApp,
    ]
);

pub fn bind_app_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-f", FocusSearch, Some("PmApp")),
        KeyBinding::new("cmd-f", FocusSearch, Some("PmApp")),
        KeyBinding::new("ctrl-right", NextTrack, Some("PmApp")),
        KeyBinding::new("ctrl-left", PrevTrack, Some("PmApp")),
        KeyBinding::new("space", TogglePlayPause, Some("PmApp && !PmTextInput")),
        KeyBinding::new("ctrl-m", ToggleMute, Some("PmApp")),
        KeyBinding::new("ctrl-q", QuitApp, Some("PmApp")),
        KeyBinding::new("cmd-q", QuitApp, Some("PmApp")),
    ]);
}

/// Scrollable view panes driven by [`SmoothScroll`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollPane {
    Main,
    Watch,
}

fn next_wheel_target(
    current_y: f32,
    prev_target: Option<f32>,
    delta_y: f32,
    min_y: f32,
) -> Option<f32> {
    let base_y = match prev_target {
        Some(prev) if (prev - current_y).signum() == delta_y.signum() => prev,
        _ => current_y,
    };
    let next_target = (base_y + delta_y).clamp(min_y, 0.0);
    ((next_target - current_y).abs() >= 0.4).then_some(next_target)
}

fn advance_scroll_step(current_y: f32, target_y: f32, min_y: f32, dt: f32) -> (f32, bool) {
    let clamped_target = target_y.clamp(min_y, 0.0);
    let diff = clamped_target - current_y;
    if diff.abs() <= 0.35 {
        (clamped_target, false)
    } else {
        let alpha = 1.0 - (-17.5 * dt.clamp(0.001, 0.05)).exp();
        (current_y + diff * alpha, true)
    }
}

/// Frame-rate-independent damped wheel scroller wrapping a GPUI [`ScrollHandle`].
pub(crate) struct SmoothScroll {
    pub(crate) handle: ScrollHandle,
    target_y: Option<f32>,
    last_tick: Option<Instant>,
    frame_pending: bool,
}

impl SmoothScroll {
    fn new() -> Self {
        Self {
            handle: ScrollHandle::new(),
            target_y: None,
            last_tick: None,
            frame_pending: false,
        }
    }

    fn reset(&mut self) {
        self.handle.set_offset(point(px(0.), px(0.)));
        self.clear_motion();
    }

    fn clear_motion(&mut self) {
        self.target_y = None;
        self.last_tick = None;
    }

    /// Converts discrete wheel line ticks (`WM_MOUSEWHEEL`) into a damped scroll target while
    /// keeping precision pixel streams (touchpad) 1:1 native.
    fn on_wheel(&mut self, event: &ScrollEvent, line_height: gpui::Pixels) -> bool {
        let ScrollDelta::Lines(lines) = event.delta else {
            self.clear_motion();
            return false;
        };
        if lines.y == 0.0 {
            return false;
        }

        let px_per_line = (f32::from(line_height) * 1.65).max(32.0);
        let delta_y = lines.y * px_per_line;
        let current_y = f32::from(self.handle.offset().y);
        let min_y = -f32::from(self.handle.max_offset().y).max(0.0);

        self.target_y = next_wheel_target(current_y, self.target_y, delta_y, min_y);
        if self.target_y.is_none() {
            self.last_tick = None;
        }
        true
    }

    /// Advances the scroll offset one display frame toward `target_y` using exponential decay.
    fn step(&mut self, now: Instant) -> bool {
        let Some(target) = self.target_y else {
            self.last_tick = None;
            return false;
        };
        let min_y = -f32::from(self.handle.max_offset().y).max(0.0);
        let current = f32::from(self.handle.offset().y);
        let dt = self
            .last_tick
            .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
            .unwrap_or(1.0 / 60.0);
        self.last_tick = Some(now);

        let (next_y, keep_going) = advance_scroll_step(current, target, min_y, dt);
        if keep_going {
            self.target_y = Some(target.clamp(min_y, 0.0));
        } else {
            self.clear_motion();
        }
        self.handle.set_offset(point(px(0.), px(next_y)));
        keep_going
    }
}

/// Root GPUI view entity for `pineapplemusic`.
pub struct PineappleApp {
    pub(crate) runtime: tokio::runtime::Runtime,
    pub(crate) config_path: PathBuf,
    pub(crate) config: AppConfig,
    pub(crate) palette: ThemePalette,
    pub(crate) focus_handle: FocusHandle,

    pub(crate) ytm: Option<YtmClient>,
    pub(crate) ytm_connecting: bool,
    pub(crate) audio: AudioEngine,
    pub(crate) plugin_host: Arc<PluginHost>,
    pub(crate) lyrics_plugin: Arc<LyricsPlugin>,

    pub(crate) backend_tx: mpsc::UnboundedSender<BackendMsg>,

    pub(crate) nav_tab: NavTab,
    pub(crate) detail_page: Option<DetailPage>,
    pub(crate) sidebar_collapsed: bool,
    pub(crate) menu_open: bool,
    pub(crate) header_scrolled: bool,
    pub(crate) main_scroll: SmoothScroll,
    pub(crate) watch_scroll: SmoothScroll,
    pub(crate) view_transition_gen: u64,
    pub(crate) watch_transition_gen: u64,
    pub(crate) menu_transition_gen: u64,
    pub(crate) now_playing_open: bool,
    pub(crate) watch_tab: WatchTab,
    pub(crate) mini_mode: bool,
    pub(crate) shelf_offsets: HashMap<String, usize>,

    pub(crate) search_input: Entity<TextInput>,
    pub(crate) cookie_input: Entity<TextInput>,
    pub(crate) scrobble_token_input: Entity<TextInput>,

    pub(crate) artwork_cache: Entity<BoundedImageCache>,
    pub(crate) webview: WebViewBridge,
    pub(crate) webview_ready: bool,
    pub(crate) webview_error: Option<String>,
    active_cookie: Option<String>,
    pub(crate) player_bar: Entity<PlaybackBarView>,
    pub(crate) spectrum_view: Entity<SpectrumView>,
    pub(crate) eq_sliders: [SliderState; 10],

    pub(crate) queue: QueueState,
    pub(crate) snapshot: PlaybackSnapshot,
    pub(crate) lyrics: Option<(String, Lyrics)>,
    last_lyric_active_idx: Option<usize>,
    config_dirty_since: Option<Instant>,
    window_bounds_ready_at: Instant,
    pub(crate) last_maximized: bool,

    pub(crate) home_page: Option<BrowsePage>,
    pub(crate) home_chips: Vec<HomeChip>,
    pub(crate) home_background_url: Option<String>,
    pub(crate) blurred_cover_bg: Option<(String, Arc<RenderImage>)>,
    pub(crate) explore_page: Option<BrowsePage>,
    pub(crate) is_loading_more_home: bool,
    pub(crate) is_loading_more_detail: bool,
    pub(crate) search_results: Option<SearchResults>,
    pub(crate) downloads: Vec<PathBuf>,
    pub(crate) plugins_state: Vec<(PluginMetadata, bool)>,
    pub(crate) downloading_ids: HashSet<String>,

    pub(crate) is_loading_feed: bool,
    pub(crate) is_searching: bool,
    pub(crate) status_banner: Option<String>,
    pub(crate) oauth_pending: Option<(OAuth2ClientID, DeviceAndUserCode)>,
}

impl Focusable for PineappleApp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl PineappleApp {
    pub fn new(
        runtime: tokio::runtime::Runtime,
        config_path: PathBuf,
        config: AppConfig,
        plugin_host: Arc<PluginHost>,
        lyrics_plugin: Arc<LyricsPlugin>,
        plugin_cmd_rx: mpsc::UnboundedReceiver<PluginCommand>,
        main_hwnd: Option<isize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let palette = ThemePalette::from_config(&config.theme);
        let (audio, audio_rx) = AudioEngine::spawn(&config.audio);
        let (backend_tx, backend_rx) = mpsc::unbounded_channel();

        let search_input = cx.new(|cx| {
            TextInput::new("Search songs, albums, artists, podcasts", palette, cx).frameless()
        });
        let cookie_input =
            cx.new(|cx| TextInput::new("Optional YouTube Music Cookie header...", palette, cx));
        let scrobble_token_input =
            cx.new(|cx| TextInput::new("ListenBrainz user token...", palette, cx));

        if let Some(token) = config
            .plugins
            .get("scrobbler")
            .and_then(|p| p.settings.get("listenbrainz_token"))
            .and_then(|v| v.as_str())
        {
            scrobble_token_input.update(cx, |input, cx| input.set_text(token.to_owned(), cx));
        }

        cx.subscribe(&search_input, |this, _, ev: &TextInputEvent, cx| {
            let TextInputEvent::Submitted(query) = ev;
            this.submit_search(query.clone(), cx);
        })
        .detach();

        let downloads = list_downloaded_files(&config.resolved_downloads_dir());
        let plugins_state = runtime.block_on(plugin_host.snapshot());
        let mut snapshot = PlaybackSnapshot::default();
        snapshot.volume = config.audio.volume;
        snapshot.muted = config.audio.muted;

        let artwork_cache = BoundedImageCache::new(DEFAULT_IMAGE_CACHE_CAPACITY, cx);
        let (webview_tx, webview_rx) = mpsc::unbounded_channel();
        let webview_dir = config_path
            .parent()
            .map(|p| p.join("webview2"))
            .unwrap_or_else(|| AppConfig::default_config_dir().join("webview2"));
        let webview = WebViewBridge::spawn(webview_dir, main_hwnd, webview_tx);
        let app_weak = cx.weak_entity();
        let bar_snapshot = snapshot.clone();
        let player_bar = cx.new(|_| PlaybackBarView::new(app_weak, bar_snapshot, palette));
        let spectrum_view = cx.new(|_| SpectrumView::new(palette));
        let last_maximized = config.window.maximized;

        let app = Self {
            runtime,
            config_path,
            config,
            palette,
            focus_handle: cx.focus_handle(),
            ytm: None,
            ytm_connecting: true,
            audio,
            plugin_host,
            lyrics_plugin,
            backend_tx,
            nav_tab: NavTab::Home,
            detail_page: None,
            sidebar_collapsed: false,
            menu_open: false,
            header_scrolled: false,
            main_scroll: SmoothScroll::new(),
            watch_scroll: SmoothScroll::new(),
            view_transition_gen: 0,
            watch_transition_gen: 0,
            menu_transition_gen: 0,
            now_playing_open: false,
            watch_tab: WatchTab::UpNext,
            mini_mode: false,
            shelf_offsets: HashMap::new(),
            search_input,
            cookie_input,
            scrobble_token_input,
            artwork_cache,
            webview,
            webview_ready: false,
            webview_error: None,
            active_cookie: None,
            player_bar,
            spectrum_view,
            eq_sliders: std::array::from_fn(|_| SliderState::new()),
            queue: QueueState::new(),
            snapshot,
            lyrics: None,
            last_lyric_active_idx: None,
            config_dirty_since: None,
            window_bounds_ready_at: Instant::now() + Duration::from_millis(600),
            last_maximized,
            home_page: None,
            home_chips: Vec::new(),
            home_background_url: None,
            blurred_cover_bg: None,
            explore_page: None,
            is_loading_more_home: false,
            is_loading_more_detail: false,
            search_results: None,
            downloads,
            plugins_state,
            downloading_ids: HashSet::new(),
            is_loading_feed: false,
            is_searching: false,
            status_banner: Some("Connecting to YouTube Music InnerTube...".to_owned()),
            oauth_pending: None,
        };

        app.spawn_event_pump(backend_rx, audio_rx, plugin_cmd_rx, webview_rx, cx);
        app.connect_ytm(None);
        cx.observe_window_bounds(window, |this, window, cx| {
            if this.record_window_bounds(window, false) {
                cx.notify();
            }
        })
        .detach();
        app
    }

    fn spawn_event_pump(
        &self,
        mut backend_rx: mpsc::UnboundedReceiver<BackendMsg>,
        mut audio_rx: mpsc::UnboundedReceiver<AudioEvent>,
        mut plugin_cmd_rx: mpsc::UnboundedReceiver<PluginCommand>,
        mut webview_rx: mpsc::UnboundedReceiver<WebViewEvent>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let mut last_plugin_tick = Instant::now();
            let mut interval = Duration::from_millis(60);
            loop {
                cx.background_executor().timer(interval).await;

                let mut msgs = Vec::new();
                while let Ok(msg) = backend_rx.try_recv() {
                    msgs.push(msg);
                }
                let mut audio_events = Vec::new();
                while let Ok(ev) = audio_rx.try_recv() {
                    audio_events.push(ev);
                }
                let mut plugin_cmds = Vec::new();
                while let Ok(cmd) = plugin_cmd_rx.try_recv() {
                    plugin_cmds.push(cmd);
                }
                let mut webview_events = Vec::new();
                while let Ok(ev) = webview_rx.try_recv() {
                    webview_events.push(ev);
                }

                let next_interval = this
                    .update(cx, |app, cx| {
                        let mut root_dirty = false;
                        let mut live_dirty = false;

                        for msg in msgs {
                            app.handle_backend_msg(msg, cx);
                            root_dirty = true;
                            live_dirty = true;
                        }
                        for ev in audio_events {
                            app.handle_audio_event(ev, cx);
                            root_dirty = true;
                            live_dirty = true;
                        }
                        for cmd in plugin_cmds {
                            app.handle_plugin_command(cmd, cx);
                            root_dirty = true;
                            live_dirty = true;
                        }
                        for ev in webview_events {
                            app.handle_webview_event(ev, cx);
                            root_dirty = true;
                            live_dirty = true;
                        }

                        let live_status = app.audio.status();
                        if live_status == PlaybackStatus::Playing {
                            let pos = app.audio.position();
                            app.snapshot.position = pos;
                            if let Some(dur) = app.audio.duration() {
                                app.snapshot.duration = Some(dur);
                            }

                            if !app.mini_mode {
                                let dur = app.snapshot.duration;
                                app.player_bar.update(cx, |bar, cx| {
                                    bar.update_progress(pos, dur, cx);
                                });

                                let showing_equalizer = !app.now_playing_open
                                    && app.detail_page.is_none()
                                    && app.nav_tab == NavTab::Equalizer;
                                let showing_lyrics = (app.now_playing_open
                                    && app.watch_tab == WatchTab::Lyrics)
                                    || (!app.now_playing_open
                                        && app.detail_page.is_none()
                                        && app.nav_tab == NavTab::Lyrics);

                                if showing_equalizer {
                                    let spectrum = app.audio.spectrum();
                                    app.snapshot.spectrum = spectrum;
                                    let palette = app.palette;
                                    app.spectrum_view.update(cx, |view, cx| {
                                        view.update_spectrum(spectrum, palette, cx);
                                    });
                                } else if showing_lyrics {
                                    let active_idx = app
                                        .lyrics
                                        .as_ref()
                                        .and_then(|(_, l)| l.active_line_at(pos));
                                    if active_idx != app.last_lyric_active_idx {
                                        app.last_lyric_active_idx = active_idx;
                                        root_dirty = true;
                                    }
                                }
                            }

                            // Dispatch PositionTick every ~400 ms to SponsorBlock / Scrobbler plugins.
                            if last_plugin_tick.elapsed() >= Duration::from_millis(400) {
                                last_plugin_tick = Instant::now();
                                app.dispatch_plugin_event(PluginEvent::PositionTick {
                                    position: app.snapshot.position,
                                    duration: app.snapshot.duration,
                                });
                            }
                        }

                        app.flush_config_if_due();

                        if app.update_header_scrolled_flag() {
                            root_dirty = true;
                        }

                        if live_dirty {
                            app.sync_live_views(cx);
                        }
                        if root_dirty {
                            cx.notify();
                        }

                        if matches!(live_status, PlaybackStatus::Playing | PlaybackStatus::Loading)
                            && !app.mini_mode
                        {
                            Duration::from_millis(16)
                        } else {
                            Duration::from_millis(60)
                        }
                    })
                    .ok();

                match next_interval {
                    Some(d) => interval = d,
                    None => break,
                }
            }
        })
        .detach();
    }

    pub(crate) fn connect_ytm(&self, cookie: Option<String>) {
        let tx = self.backend_tx.clone();
        self.runtime.spawn(async move {
            let res = YtmClient::connect(cookie)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::YtmReady(res));
        });
    }

    fn dispatch_plugin_event(&self, event: PluginEvent) {
        let host = self.plugin_host.clone();
        self.runtime.spawn(async move {
            host.dispatch(&event).await;
        });
    }

    fn handle_backend_msg(&mut self, msg: BackendMsg, cx: &mut Context<Self>) {
        match msg {
            BackendMsg::YtmReady(Ok(client)) => {
                info!("YouTube Music InnerTube session initialized");
                let lyrics_plugin = self.lyrics_plugin.clone();
                let ytm_for_lyrics = client.clone();
                self.runtime.spawn(async move {
                    lyrics_plugin.set_ytm(ytm_for_lyrics).await;
                });
                self.ytm = Some(client);
                self.ytm_connecting = false;
                self.status_banner = None;
                self.dispatch_plugin_event(PluginEvent::AppStarted);
                self.load_home();
                self.explore_page = None;
                if self.nav_tab == NavTab::Explore {
                    self.load_explore();
                }
            }
            BackendMsg::YtmReady(Err(err)) => {
                error!(%err, "failed to connect to InnerTube");
                self.ytm_connecting = false;
                self.status_banner = Some(format!("InnerTube offline: {err}"));
            }
            BackendMsg::HomePageLoaded { page: Ok(feed), append } => {
                self.is_loading_feed = false;
                self.is_loading_more_home = false;
                if append {
                    if let Some(existing) = &mut self.home_page {
                        existing.shelves.extend(feed.shelves);
                        existing.continuation = feed.continuation;
                    } else {
                        self.home_chips = feed.chips.clone();
                        self.home_background_url = feed.background_url.clone();
                        self.home_page = Some(feed);
                    }
                } else {
                    self.home_chips = feed.chips.clone();
                    self.home_background_url = feed.background_url.clone();
                    self.home_page = Some(feed);
                    self.shelf_offsets.retain(|k, _| !k.starts_with("home_"));
                }
            }
            BackendMsg::HomePageLoaded { page: Err(err), append } => {
                self.is_loading_feed = false;
                self.is_loading_more_home = false;
                warn!(%err, append, "home feed load failed");
                if !append {
                    self.status_banner = Some(format!("Home feed unavailable: {err}"));
                }
            }
            BackendMsg::ExplorePageLoaded(Ok(page)) => {
                self.explore_page = Some(page);
                self.shelf_offsets.retain(|k, _| !k.starts_with("explore_"));
            }
            BackendMsg::ExplorePageLoaded(Err(err)) => {
                warn!(%err, "explore feed load failed");
            }
            BackendMsg::WatchPlaylistLoaded(Ok(tracks)) => {
                if tracks.is_empty() {
                    self.status_banner = Some("No playable tracks returned for that mix".to_owned());
                } else {
                    let cloned = self.queue.replace_all(tracks, 0).cloned();
                    self.start_current_queue_track(cloned, cx);
                }
            }
            BackendMsg::WatchPlaylistLoaded(Err(err)) => {
                self.status_banner = Some(format!("Failed to load mix: {err}"));
            }
            BackendMsg::SearchLoaded(Ok(results)) => {
                self.is_searching = false;
                self.search_results = Some(results);
                self.status_banner = None;
                self.shelf_offsets.retain(|k, _| !k.starts_with("search_"));
            }
            BackendMsg::SearchLoaded(Err(err)) => {
                self.is_searching = false;
                self.status_banner = Some(format!("Search failed: {err}"));
            }
            BackendMsg::DetailLoaded(Ok(detail)) => {
                self.is_loading_feed = false;
                self.is_loading_more_detail = false;
                self.menu_open = false;
                let append_browse = match (&mut self.detail_page, &detail) {
                    (Some(DetailPage::Browse(existing)), DetailPage::Browse(next))
                        if existing.browse_id == next.browse_id && existing.continuation.is_some() && next.title.is_none() =>
                    {
                        existing.shelves.extend(next.shelves.clone());
                        existing.continuation = next.continuation.clone();
                        true
                    }
                    _ => false,
                };
                if append_browse {
                    return;
                }
                self.reset_main_scroll();
                let blur_url = match &detail {
                    DetailPage::Album(album) => album
                        .background_url
                        .clone()
                        .or_else(|| album.summary.thumbnails.first().map(|t| t.url.clone())),
                    DetailPage::Playlist(playlist) => playlist
                        .background_url
                        .clone()
                        .or_else(|| playlist.summary.thumbnails.first().map(|t| t.url.clone())),
                    DetailPage::Browse(page) => page.background_url.clone(),
                    DetailPage::Artist(_) => None,
                };
                if let Some(url) = blur_url {
                    self.request_blurred_background(url);
                }
                self.detail_page = Some(detail);
                self.bump_view_transition();
            }
            BackendMsg::BlurredBackgroundReady { url, image } => {
                self.blurred_cover_bg = Some((url, image));
            }
            BackendMsg::DetailLoaded(Err(err)) => {
                self.is_loading_feed = false;
                self.is_loading_more_detail = false;
                self.status_banner = Some(format!("Failed to load details: {err}"));
            }
            BackendMsg::RadioLoaded(Ok(tracks)) => {
                let mut added = 0usize;
                for track in tracks {
                    if !self
                        .queue
                        .tracks()
                        .iter()
                        .any(|t| t.video_id == track.video_id)
                    {
                        self.queue.enqueue(track);
                        added += 1;
                    }
                }
                self.status_banner = Some(format!("Added {added} radio tracks to queue"));
            }
            BackendMsg::RadioLoaded(Err(err)) => {
                self.status_banner = Some(format!("Radio lookup failed: {err}"));
            }
            BackendMsg::StreamReady {
                video_id,
                url,
                user_agent,
                mime_type,
                content_length,
                duration,
                initial_bytes,
                live_response,
            } => {
                let is_current = self
                    .queue
                    .current_track()
                    .is_some_and(|t| t.video_id == video_id);
                if !is_current {
                    return;
                }
                if let Some(client) = self.ytm.as_ref() {
                    if let Err(err) = self.audio.play_http(
                        self.runtime.handle().clone(),
                        client.http_client().clone(),
                        url,
                        Some(user_agent),
                        Some(mime_type),
                        content_length,
                        duration,
                        initial_bytes,
                        live_response.and_then(|b| b.take()),
                    ) {
                        self.status_banner = Some(format!("Audio error: {err}"));
                    }
                }
            }
            BackendMsg::StreamInnerTubeFailed { video_id, error } => {
                let is_current = self
                    .queue
                    .current_track()
                    .is_some_and(|t| t.video_id == video_id);
                if !is_current {
                    return;
                }
                if self.webview_ready && !error.contains("not a playable video ID") {
                    warn!(%video_id, %error, "InnerTube stream lookup failed, falling back to WebView2");
                    self.status_banner = Some("Resolving stream via web player...".to_owned());
                    self.webview.resolve_stream(video_id);
                } else {
                    self.snapshot.status = PlaybackStatus::Stopped;
                    self.status_banner = Some(format!("Stream error: {error}"));
                }
            }
            BackendMsg::StreamFailed { video_id, error } => {
                let is_current = self
                    .queue
                    .current_track()
                    .is_some_and(|t| t.video_id == video_id);
                if is_current {
                    self.snapshot.status = PlaybackStatus::Stopped;
                    self.status_banner = Some(format!("Stream error: {error}"));
                }
            }
            BackendMsg::DownloadFinished { title, result } => {
                self.downloads = list_downloaded_files(&self.config.resolved_downloads_dir());
                self.downloading_ids.clear();
                match result {
                    Ok(path) => {
                        self.status_banner = Some(format!(
                            "Downloaded \"{title}\" -> {}",
                            path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
                        ));
                    }
                    Err(err) => {
                        self.status_banner = Some(format!("Download failed: {err}"));
                    }
                }
            }
            BackendMsg::OAuthCodeReady(Ok((client, code))) => {
                self.status_banner = Some(format!(
                    "Open {} and enter code: {}",
                    code.verification_url, code.user_code
                ));
                self.oauth_pending = Some((client, code));
            }
            BackendMsg::OAuthCodeReady(Err(err)) => {
                self.status_banner = Some(format!("OAuth start failed: {err}"));
            }
            BackendMsg::OAuthSignedIn(Ok(_tokens)) => {
                self.oauth_pending = None;
                self.status_banner = Some("Signed in via Google OAuth2!".to_owned());
                self.load_home();
            }
            BackendMsg::OAuthSignedIn(Err(err)) => {
                self.status_banner = Some(format!("OAuth sign-in failed: {err}"));
            }
        }
        let _ = cx;
    }

    fn handle_audio_event(&mut self, event: AudioEvent, cx: &mut Context<Self>) {
        match event {
            AudioEvent::Loading => {
                self.snapshot.status = PlaybackStatus::Loading;
            }
            AudioEvent::Started { duration } => {
                self.snapshot.status = PlaybackStatus::Playing;
                if duration.is_some() {
                    self.snapshot.duration = duration;
                }
                self.status_banner = None;
                self.dispatch_plugin_event(PluginEvent::PlaybackChanged(PlaybackStatus::Playing));
            }
            AudioEvent::Paused => {
                self.snapshot.status = PlaybackStatus::Paused;
                self.dispatch_plugin_event(PluginEvent::PlaybackChanged(PlaybackStatus::Paused));
            }
            AudioEvent::Resumed => {
                self.snapshot.status = PlaybackStatus::Playing;
                self.dispatch_plugin_event(PluginEvent::PlaybackChanged(PlaybackStatus::Playing));
            }
            AudioEvent::Stopped => {
                self.snapshot.status = PlaybackStatus::Stopped;
                self.snapshot.spectrum = [0.0; 16];
                self.dispatch_plugin_event(PluginEvent::PlaybackChanged(PlaybackStatus::Stopped));
            }
            AudioEvent::TrackEnded => {
                self.next_track(cx);
            }
            AudioEvent::Error(err) => {
                self.snapshot.status = PlaybackStatus::Stopped;
                self.status_banner = Some(format!("Playback error: {err}"));
                self.dispatch_plugin_event(PluginEvent::PlaybackChanged(PlaybackStatus::Stopped));
            }
        }
    }

    fn handle_plugin_command(&mut self, command: PluginCommand, cx: &mut Context<Self>) {
        match command {
            PluginCommand::SeekTo(pos) => {
                self.seek_to(pos, cx);
            }
            PluginCommand::SkipTrack | PluginCommand::NextTrack => {
                self.next_track(cx);
            }
            PluginCommand::PrevTrack => {
                self.prev_track(cx);
            }
            PluginCommand::TogglePlayPause => {
                self.toggle_play_pause(cx);
            }
            PluginCommand::UpdateLyrics { video_id, lyrics } => {
                if self
                    .queue
                    .current_track()
                    .is_some_and(|t| t.video_id == video_id)
                {
                    let active_idx = lyrics.active_line_at(self.snapshot.position);
                    self.lyrics = Some((video_id, lyrics));
                    self.last_lyric_active_idx = active_idx;
                }
            }
            PluginCommand::Notify { title, body } => {
                self.status_banner = Some(format!("{title}: {body}"));
            }
        }
    }

    pub(crate) fn load_home(&mut self) {
        self.load_home_with_params(None);
    }

    pub(crate) fn load_home_with_params(&mut self, params: Option<String>) {
        let Some(client) = self.ytm.clone() else {
            return;
        };
        self.is_loading_feed = true;
        self.is_loading_more_home = false;
        let tx = self.backend_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .browse_page("FEmusic_home", params.as_deref())
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::HomePageLoaded {
                page: res,
                append: false,
            });
        });
    }

    pub(crate) fn load_more_home(&mut self) {
        if self.is_loading_more_home {
            return;
        }
        let (Some(client), Some(token)) = (
            self.ytm.clone(),
            self.home_page.as_ref().and_then(|p| p.continuation.clone()),
        ) else {
            return;
        };
        self.is_loading_more_home = true;
        let tx = self.backend_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .browse_continuation("FEmusic_home", &token)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::HomePageLoaded {
                page: res,
                append: true,
            });
        });
    }

    pub(crate) fn select_home_chip(&mut self, params: Option<String>, cx: &mut Context<Self>) {
        let switching_view =
            self.nav_tab != NavTab::Home || self.detail_page.is_some() || self.now_playing_open;
        self.nav_tab = NavTab::Home;
        self.detail_page = None;
        self.now_playing_open = false;
        self.menu_open = false;
        self.reset_main_scroll();
        if switching_view {
            self.bump_view_transition();
        }
        self.load_home_with_params(params);
        cx.notify();
    }

    /// Reproduces `music.youtube.com`'s CSS `filter: blur(80px)` backdrop on album/playlist detail pages.
    fn request_blurred_background(&self, url: String) {
        if url.is_empty()
            || self
                .blurred_cover_bg
                .as_ref()
                .is_some_and(|(existing, _)| existing == &url)
        {
            return;
        }
        let fetch_url = optimize_artwork_url(&url, 152);
        let client = self
            .ytm
            .as_ref()
            .map(|y| y.http_client().clone())
            .unwrap_or_default();
        let tx = self.backend_tx.clone();
        self.runtime.spawn(async move {
            let Ok(resp) = client.get(&fetch_url).send().await else {
                return;
            };
            let Ok(bytes) = resp.bytes().await else {
                return;
            };
            let rendered = tokio::task::spawn_blocking(move || {
                let decoded = image::load_from_memory(&bytes).ok()?;
                let resized = decoded.resize_to_fill(
                    160,
                    160,
                    image::imageops::FilterType::Triangle,
                );
                let mut bgra = resized.fast_blur(12.0).to_rgba8();
                for pixel in bgra.chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
                Some(Arc::new(RenderImage::new([image::Frame::new(bgra)])))
            })
            .await
            .ok()
            .flatten();

            if let Some(image) = rendered {
                let _ = tx.send(BackendMsg::BlurredBackgroundReady { url, image });
            }
        });
    }

    pub(crate) fn load_explore(&mut self) {
        let Some(client) = self.ytm.clone() else {
            return;
        };
        let tx = self.backend_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .browse_page("FEmusic_explore", None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::ExplorePageLoaded(res));
        });
    }

    pub(crate) fn open_browse_page(
        &mut self,
        browse_id: String,
        params: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.ytm.clone() else {
            return;
        };
        self.is_loading_feed = true;
        self.is_loading_more_detail = false;
        let tx = self.backend_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .browse_page(&browse_id, params.as_deref())
                .await
                .map(DetailPage::Browse)
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::DetailLoaded(res));
        });
        cx.notify();
    }

    pub(crate) fn load_more_detail_browse(&mut self, cx: &mut Context<Self>) {
        if self.is_loading_more_detail {
            return;
        }
        let (Some(client), Some((browse_id, token))) = (
            self.ytm.clone(),
            match &self.detail_page {
                Some(DetailPage::Browse(page)) => page
                    .continuation
                    .as_ref()
                    .map(|t| (page.browse_id.clone(), t.clone())),
                _ => None,
            },
        ) else {
            return;
        };
        self.is_loading_more_detail = true;
        let tx = self.backend_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .browse_continuation(&browse_id, &token)
                .await
                .map(DetailPage::Browse)
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::DetailLoaded(res));
        });
        cx.notify();
    }

    pub(crate) fn open_browse_target(&mut self, target: BrowseTarget, cx: &mut Context<Self>) {
        match target {
            BrowseTarget::Album { browse_id } => self.open_album(browse_id, cx),
            BrowseTarget::Artist { browse_id } => self.open_artist(browse_id, cx),
            BrowseTarget::Playlist { browse_id } => self.open_playlist(browse_id, cx),
            BrowseTarget::Page { browse_id, params } => self.open_browse_page(browse_id, params, cx),
            BrowseTarget::WatchPlaylist {
                playlist_id,
                params,
            } => {
                let Some(client) = self.ytm.clone() else {
                    return;
                };
                self.status_banner = Some("Loading mix...".to_owned());
                let tx = self.backend_tx.clone();
                self.runtime.spawn(async move {
                    let res = client
                        .watch_playlist_tracks(&playlist_id, params.as_deref())
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(BackendMsg::WatchPlaylistLoaded(res));
                });
                cx.notify();
            }
            BrowseTarget::Video { video_id, .. } => {
                self.play_track_now(
                    Track {
                        video_id,
                        title: "Loading track...".to_owned(),
                        artists: Vec::new(),
                        album: None,
                        duration: None,
                        thumbnails: Vec::new(),
                        is_explicit: false,
                    },
                    cx,
                );
            }
        }
    }

    pub(crate) fn play_browse_card(
        &mut self,
        video_id: String,
        title: String,
        subtitle: String,
        thumbnails: Vec<Thumbnail>,
        cx: &mut Context<Self>,
    ) {
        let artists = subtitle
            .split('•')
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|name| {
                vec![pm_core::ArtistRef {
                    id: None,
                    name: name.to_owned(),
                }]
            })
            .unwrap_or_default();
        self.play_track_now(
            Track {
                video_id,
                title,
                artists,
                album: None,
                duration: None,
                thumbnails,
                is_explicit: false,
            },
            cx,
        );
    }

    fn maybe_load_more_home(&mut self) {
        if self.now_playing_open
            || self.detail_page.is_some()
            || self.nav_tab != NavTab::Home
            || self.is_loading_more_home
        {
            return;
        }
        let has_more = self
            .home_page
            .as_ref()
            .is_some_and(|p| p.continuation.is_some());
        if !has_more {
            return;
        }
        let max_y = f32::from(self.main_scroll.handle.max_offset().y).max(0.0);
        let offset_y = f32::from(self.main_scroll.handle.offset().y);
        if max_y > 0.0 && (-offset_y) + 420.0 >= max_y {
            self.load_more_home();
        }
    }

    pub(crate) fn submit_search(&mut self, query: String, cx: &mut Context<Self>) {
        let trimmed = query.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        let switching_view =
            self.nav_tab != NavTab::Search || self.detail_page.is_some() || self.now_playing_open;
        self.nav_tab = NavTab::Search;
        self.detail_page = None;
        self.now_playing_open = false;
        self.menu_open = false;
        self.reset_main_scroll();
        if switching_view {
            self.bump_view_transition();
        }
        self.sync_live_views(cx);
        self.is_searching = true;
        let Some(client) = self.ytm.clone() else {
            self.is_searching = false;
            self.status_banner = Some("Still connecting to YouTube Music...".to_owned());
            cx.notify();
            return;
        };
        let tx = self.backend_tx.clone();
        self.runtime.spawn(async move {
            let res = client.search(&trimmed).await.map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::SearchLoaded(res));
        });
        cx.notify();
    }

    pub(crate) fn open_album(&mut self, browse_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.ytm.clone() else {
            return;
        };
        self.is_loading_feed = true;
        let tx = self.backend_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .album(&browse_id)
                .await
                .map(DetailPage::Album)
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::DetailLoaded(res));
        });
        cx.notify();
    }

    pub(crate) fn open_artist(&mut self, browse_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.ytm.clone() else {
            return;
        };
        self.is_loading_feed = true;
        let tx = self.backend_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .artist(&browse_id)
                .await
                .map(DetailPage::Artist)
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::DetailLoaded(res));
        });
        cx.notify();
    }

    pub(crate) fn open_playlist(&mut self, browse_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.ytm.clone() else {
            return;
        };
        self.is_loading_feed = true;
        let tx = self.backend_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .playlist(&browse_id)
                .await
                .map(DetailPage::Playlist)
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::DetailLoaded(res));
        });
        cx.notify();
    }

    pub(crate) fn play_track_now(&mut self, track: Track, cx: &mut Context<Self>) {
        let cloned = self.queue.play_now(track).clone();
        self.start_current_queue_track(Some(cloned), cx);
    }

    pub(crate) fn play_track_list(
        &mut self,
        tracks: Vec<Track>,
        start_index: usize,
        cx: &mut Context<Self>,
    ) {
        let current = self.queue.replace_all(tracks, start_index).cloned();
        self.start_current_queue_track(current, cx);
    }

    pub(crate) fn enqueue_track(&mut self, track: Track, cx: &mut Context<Self>) {
        let was_empty = self.queue.current_track().is_none();
        self.queue.enqueue(track.clone());
        if was_empty {
            self.start_current_queue_track(Some(track), cx);
        } else {
            self.status_banner = Some(format!("Queued \"{}\"", track.title));
            cx.notify();
        }
    }

    pub(crate) fn jump_queue(&mut self, index: usize, cx: &mut Context<Self>) {
        let track = self.queue.jump_to(index).cloned();
        self.start_current_queue_track(track, cx);
    }

    pub(crate) fn next_track(&mut self, cx: &mut Context<Self>) {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        let next = self.queue.advance(seed).cloned();
        if next.is_some() {
            self.start_current_queue_track(next, cx);
        } else {
            self.audio.stop();
            self.snapshot.status = PlaybackStatus::Stopped;
            self.snapshot.position = Duration::ZERO;
            self.sync_live_views(cx);
            cx.notify();
        }
    }

    pub(crate) fn prev_track(&mut self, cx: &mut Context<Self>) {
        if self.snapshot.position > Duration::from_secs(4) {
            self.seek_to(Duration::ZERO, cx);
            return;
        }
        let prev = self.queue.previous().cloned();
        self.start_current_queue_track(prev, cx);
    }

    fn start_current_queue_track(&mut self, track: Option<Track>, cx: &mut Context<Self>) {
        let Some(track) = track else {
            return;
        };
        self.snapshot.track = Some(track.clone());
        self.snapshot.status = PlaybackStatus::Loading;
        self.snapshot.position = Duration::ZERO;
        self.snapshot.duration = track.duration;
        self.lyrics = None;
        self.last_lyric_active_idx = None;

        self.dispatch_plugin_event(PluginEvent::TrackChanged(track.clone()));

        // Reject non-playable browse IDs (channels, albums, playlists) upfront before querying InnerTube.
        if !pm_ytm::convert::is_playable_video_id(&track.video_id) {
            self.audio.stop();
            self.snapshot.status = PlaybackStatus::Stopped;
            self.status_banner = Some(format!(
                "\"{}\" is not a playable track (ID: {})",
                track.title, track.video_id
            ));
            self.sync_live_views(cx);
            cx.notify();
            return;
        }

        // Play directly from offline downloads folder when cached locally.
        if let Some(local_path) =
            find_downloaded_track(&self.config.resolved_downloads_dir(), &track.video_id)
        {
            if let Err(err) = self.audio.play_file(local_path, track.duration) {
                self.status_banner = Some(format!("Local playback failed: {err}"));
            }
            self.sync_live_views(cx);
            cx.notify();
            return;
        }

        let Some(client) = self.ytm.clone() else {
            self.snapshot.status = PlaybackStatus::Stopped;
            self.status_banner = Some("YouTube Music client is not ready yet".to_owned());
            self.sync_live_views(cx);
            cx.notify();
            return;
        };

        let tx = self.backend_tx.clone();
        let quality = self.config.audio.preferred_quality;
        let video_id = track.video_id.clone();
        let duration_hint = track.duration;
        self.runtime.spawn(async move {
            match client.resolve_audio_stream(&video_id, quality).await {
                Ok(stream) => {
                    let _ = tx.send(BackendMsg::StreamReady {
                        video_id,
                        url: stream.url,
                        user_agent: stream.user_agent.to_owned(),
                        mime_type: stream.mime_type,
                        content_length: stream.content_length,
                        duration: stream.duration.or(duration_hint),
                        initial_bytes: stream.initial_bytes,
                        live_response: stream.live_response,
                    });
                }
                Err(err) => {
                    let _ = tx.send(BackendMsg::StreamInnerTubeFailed {
                        video_id,
                        error: err.to_string(),
                    });
                }
            }
        });
        self.sync_live_views(cx);
        cx.notify();
    }

    pub(crate) fn toggle_play_pause(&mut self, cx: &mut Context<Self>) {
        match self.snapshot.status {
            PlaybackStatus::Playing | PlaybackStatus::Paused => self.audio.toggle_play_pause(),
            PlaybackStatus::Stopped => {
                if let Some(track) = self.queue.current_track().cloned() {
                    self.start_current_queue_track(Some(track), cx);
                }
            }
            PlaybackStatus::Loading => {}
        }
    }

    pub(crate) fn seek_to(&mut self, pos: Duration, cx: &mut Context<Self>) {
        self.snapshot.position = pos;
        self.audio.seek(pos);
        self.last_lyric_active_idx = self
            .lyrics
            .as_ref()
            .and_then(|(_, l)| l.active_line_at(pos));
        self.sync_live_views(cx);
    }

    pub(crate) fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        let clamped = volume.clamp(0.0, 1.0);
        self.config.audio.volume = clamped;
        self.snapshot.volume = clamped;
        self.audio.set_volume(clamped);
        if clamped > 0.0 && self.config.audio.muted {
            self.config.audio.muted = false;
            self.snapshot.muted = false;
            self.audio.set_muted(false);
        }
        self.mark_config_dirty();
        self.sync_live_views(cx);
    }

    pub(crate) fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.config.audio.muted = !self.config.audio.muted;
        self.snapshot.muted = self.config.audio.muted;
        self.audio.set_muted(self.config.audio.muted);
        self.save_config();
        self.sync_live_views(cx);
        cx.notify();
    }

    pub(crate) fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        let next = !self.queue.shuffle();
        self.queue.set_shuffle(next);
        self.snapshot.shuffle = next;
        self.sync_live_views(cx);
        cx.notify();
    }

    pub(crate) fn cycle_repeat(&mut self, cx: &mut Context<Self>) {
        let next = self.queue.repeat().next();
        self.queue.set_repeat(next);
        self.snapshot.repeat = next;
        self.sync_live_views(cx);
        cx.notify();
    }

    pub(crate) fn fill_radio_from_current(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.ytm.clone() else {
            return;
        };
        let Some(video_id) = self.queue.current_track().map(|t| t.video_id.clone()) else {
            self.status_banner = Some("Play a track first to load YouTube Music Radio".to_owned());
            cx.notify();
            return;
        };
        let tx = self.backend_tx.clone();
        self.runtime.spawn(async move {
            let res = client.radio_tracks(&video_id).await.map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::RadioLoaded(res));
        });
    }

    pub(crate) fn download_track(&mut self, track: Track, cx: &mut Context<Self>) {
        let Some(client) = self.ytm.clone() else {
            return;
        };
        if !self.downloading_ids.insert(track.video_id.clone()) {
            return;
        }
        let dir = self.config.resolved_downloads_dir();
        let quality = self.config.audio.preferred_quality;
        let tx = self.backend_tx.clone();
        let title = track.title.clone();
        self.status_banner = Some(format!("Downloading \"{title}\"..."));

        self.runtime.spawn(async move {
            let res = download_track(&client, &track, &dir, quality)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::DownloadFinished { title, result: res });
        });
        cx.notify();
    }

    pub(crate) fn play_local_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let file_stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Offline Track")
            .to_owned();
        let track = Track {
            video_id: format!("local:{file_stem}"),
            title: file_stem,
            artists: Vec::new(),
            album: None,
            duration: None,
            thumbnails: Vec::new(),
            is_explicit: false,
        };
        self.queue.play_now(track.clone());
        self.snapshot.track = Some(track);
        self.snapshot.status = PlaybackStatus::Loading;
        self.snapshot.position = Duration::ZERO;
        self.lyrics = None;
        self.last_lyric_active_idx = None;
        if let Err(err) = self.audio.play_file(path, None) {
            self.status_banner = Some(format!("Playback error: {err}"));
        }
        self.sync_live_views(cx);
        cx.notify();
    }

    pub(crate) fn apply_eq_preset(&mut self, preset_idx: usize, cx: &mut Context<Self>) {
        if let Some(preset) = EQ_PRESETS.get(preset_idx) {
            self.config.audio.eq_enabled = preset.name != "Flat";
            self.config.audio.eq_gains_db = preset.gains_db;
            self.audio.apply_config(&self.config.audio);
            self.save_config();
            cx.notify();
        }
    }

    pub(crate) fn set_eq_band(&mut self, band: usize, gain_db: f32, cx: &mut Context<Self>) {
        if band < 10 {
            self.config.audio.eq_enabled = true;
            self.config.audio.eq_gains_db[band] = gain_db.clamp(-12.0, 12.0);
            self.audio.apply_config(&self.config.audio);
            self.mark_config_dirty();
            cx.notify();
        }
    }

    pub(crate) fn toggle_eq_enabled(&mut self, cx: &mut Context<Self>) {
        self.config.audio.eq_enabled = !self.config.audio.eq_enabled;
        self.audio.apply_config(&self.config.audio);
        self.save_config();
        cx.notify();
    }

    pub(crate) fn toggle_compressor(&mut self, cx: &mut Context<Self>) {
        self.config.audio.compressor_enabled = !self.config.audio.compressor_enabled;
        self.audio.apply_config(&self.config.audio);
        self.save_config();
        cx.notify();
    }

    pub(crate) fn toggle_skip_silences(&mut self, cx: &mut Context<Self>) {
        self.config.audio.skip_silences = !self.config.audio.skip_silences;
        self.audio.apply_config(&self.config.audio);
        self.save_config();
        cx.notify();
    }

    pub(crate) fn set_crossfade_ms(&mut self, ms: u32, cx: &mut Context<Self>) {
        self.config.audio.crossfade_ms = ms;
        self.audio.apply_config(&self.config.audio);
        self.save_config();
        cx.notify();
    }

    pub(crate) fn toggle_plugin(&mut self, id: &'static str, cx: &mut Context<Self>) {
        let currently_enabled = self
            .plugins_state
            .iter()
            .find(|(meta, _)| meta.id == id)
            .map(|(_, enabled)| *enabled)
            .unwrap_or(false);
        let next = !currently_enabled;
        self.runtime.block_on(self.plugin_host.set_enabled(id, next));
        self.plugins_state = self.runtime.block_on(self.plugin_host.snapshot());
        self.config.set_plugin_enabled(id, next);
        self.save_config();
        cx.notify();
    }

    pub(crate) fn set_theme_preset(&mut self, preset: &str, cx: &mut Context<Self>) {
        self.config.theme.preset = preset.to_owned();
        self.palette = ThemePalette::from_config(&self.config.theme);
        let palette = self.palette;
        self.search_input.update(cx, |i, cx| i.set_palette(palette, cx));
        self.cookie_input.update(cx, |i, cx| i.set_palette(palette, cx));
        self.scrobble_token_input
            .update(cx, |i, cx| i.set_palette(palette, cx));
        self.save_config();
        self.sync_live_views(cx);
        cx.notify();
    }

    fn scroll_mut(&mut self, pane: ScrollPane) -> &mut SmoothScroll {
        match pane {
            ScrollPane::Main => &mut self.main_scroll,
            ScrollPane::Watch => &mut self.watch_scroll,
        }
    }

    fn bump_view_transition(&mut self) {
        self.view_transition_gen = self.view_transition_gen.wrapping_add(1);
    }

    fn update_header_scrolled_flag(&mut self) -> bool {
        let scrolled = !self.now_playing_open && self.main_scroll.handle.offset().y < px(-4.0);
        if scrolled != self.header_scrolled {
            self.header_scrolled = scrolled;
            true
        } else {
            false
        }
    }

    fn schedule_scroll_frame(
        &mut self,
        pane: ScrollPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scroll = self.scroll_mut(pane);
        if scroll.frame_pending || scroll.target_y.is_none() {
            return;
        }
        scroll.frame_pending = true;
        let entity = cx.entity().downgrade();
        window.on_next_frame(move |window, app_cx| {
            let _ = entity.update(app_cx, |this, cx| {
                this.advance_smooth_scroll(pane, window, cx);
            });
        });
    }

    fn advance_smooth_scroll(
        &mut self,
        pane: ScrollPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keep_going = {
            let scroll = self.scroll_mut(pane);
            scroll.frame_pending = false;
            scroll.step(Instant::now())
        };
        if pane == ScrollPane::Main {
            self.update_header_scrolled_flag();
            self.maybe_load_more_home();
        }
        if keep_going {
            self.schedule_scroll_frame(pane, window, cx);
        }
        cx.notify();
    }

    pub(crate) fn on_pane_scroll(
        &mut self,
        pane: ScrollPane,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line_height = window.line_height();
        if self.scroll_mut(pane).on_wheel(event, line_height) {
            cx.stop_propagation();
            self.schedule_scroll_frame(pane, window, cx);
            return;
        }

        if pane == ScrollPane::Main {
            let entity = cx.entity().downgrade();
            cx.defer(move |app_cx| {
                let _ = entity.update(app_cx, |this, cx| {
                    this.sync_header_scrolled(cx);
                });
            });
        }
    }

    pub(crate) fn reset_main_scroll(&mut self) {
        self.main_scroll.reset();
        self.header_scrolled = false;
    }

    pub(crate) fn sync_header_scrolled(&mut self, cx: &mut Context<Self>) {
        self.maybe_load_more_home();
        if self.update_header_scrolled_flag() {
            cx.notify();
        }
    }

    pub(crate) fn close_detail(&mut self, cx: &mut Context<Self>) {
        if self.detail_page.take().is_some() {
            self.reset_main_scroll();
            self.bump_view_transition();
            cx.notify();
        }
    }

    pub(crate) fn toggle_menu(&mut self, cx: &mut Context<Self>) {
        if !self.menu_open {
            self.menu_transition_gen = self.menu_transition_gen.wrapping_add(1);
        }
        self.menu_open = !self.menu_open;
        cx.notify();
    }

    pub(crate) fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu_open {
            self.menu_open = false;
            cx.notify();
        }
    }

    pub(crate) fn select_nav_tab(&mut self, tab: NavTab, cx: &mut Context<Self>) {
        let switching_view =
            self.nav_tab != tab || self.detail_page.is_some() || self.now_playing_open;
        self.nav_tab = tab;
        self.detail_page = None;
        self.now_playing_open = false;
        self.menu_open = false;
        self.reset_main_scroll();
        if switching_view {
            self.bump_view_transition();
        }
        if tab == NavTab::Explore && self.explore_page.is_none() {
            self.load_explore();
        } else if tab == NavTab::Lyrics {
            self.last_lyric_active_idx = self
                .lyrics
                .as_ref()
                .and_then(|(_, l)| l.active_line_at(self.snapshot.position));
        } else if tab == NavTab::Equalizer {
            self.snapshot.spectrum = self.audio.spectrum();
        }
        self.sync_live_views(cx);
        cx.notify();
    }

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        self.menu_open = false;
        cx.notify();
    }

    pub(crate) fn toggle_now_playing(&mut self, cx: &mut Context<Self>) {
        self.now_playing_open = !self.now_playing_open;
        self.menu_open = false;
        self.bump_view_transition();
        if self.now_playing_open {
            self.watch_scroll.reset();
            if self.watch_tab == WatchTab::Lyrics {
                self.last_lyric_active_idx = self
                    .lyrics
                    .as_ref()
                    .and_then(|(_, l)| l.active_line_at(self.snapshot.position));
            }
        }
        self.sync_live_views(cx);
        cx.notify();
    }

    pub(crate) fn set_watch_tab(&mut self, tab: WatchTab, cx: &mut Context<Self>) {
        if self.watch_tab != tab {
            self.watch_tab = tab;
            self.watch_scroll.reset();
            self.watch_transition_gen = self.watch_transition_gen.wrapping_add(1);
        }
        if tab == WatchTab::Lyrics {
            self.last_lyric_active_idx = self
                .lyrics
                .as_ref()
                .and_then(|(_, l)| l.active_line_at(self.snapshot.position));
        }
        cx.notify();
    }

    pub(crate) fn page_shelf(
        &mut self,
        key: String,
        delta: isize,
        total: usize,
        page_size: usize,
        cx: &mut Context<Self>,
    ) {
        let max_offset = total.saturating_sub(page_size);
        let cur = self.shelf_offsets.get(&key).copied().unwrap_or(0);
        let next = if delta < 0 {
            cur.saturating_sub(delta.unsigned_abs())
        } else {
            (cur + delta as usize).min(max_offset)
        };
        if next != cur {
            self.shelf_offsets.insert(key, next);
            cx.notify();
        }
    }

    pub(crate) fn download_current_track(&mut self, cx: &mut Context<Self>) {
        if let Some(track) = self.snapshot.track.clone() {
            self.download_track(track, cx);
        }
    }

    pub(crate) fn clear_queue(&mut self, cx: &mut Context<Self>) {
        self.queue.clear();
        self.audio.stop();
        self.snapshot.track = None;
        self.snapshot.status = PlaybackStatus::Stopped;
        self.snapshot.position = Duration::ZERO;
        self.snapshot.spectrum = [0.0; 16];
        self.sync_live_views(cx);
        cx.notify();
    }

    fn sync_live_views(&self, cx: &mut Context<Self>) {
        let snapshot = self.snapshot.clone();
        let palette = self.palette;
        let now_playing_open = self.now_playing_open;
        let is_downloading = snapshot
            .track
            .as_ref()
            .is_some_and(|t| self.downloading_ids.contains(&t.video_id));
        self.player_bar.update(cx, |bar, cx| {
            bar.sync(snapshot, palette, now_playing_open, is_downloading, cx);
        });
        let spectrum = self.snapshot.spectrum;
        self.spectrum_view.update(cx, |view, cx| {
            view.update_spectrum(spectrum, palette, cx);
        });
    }

    fn mark_config_dirty(&mut self) {
        self.config_dirty_since = Some(Instant::now());
    }

    fn flush_config_if_due(&mut self) {
        if let Some(dirty_at) = self.config_dirty_since
            && dirty_at.elapsed() >= Duration::from_millis(400)
        {
            self.config_dirty_since = None;
            self.save_config();
        }
    }

    pub(crate) fn cycle_theme(&mut self, cx: &mut Context<Self>) {
        let next = next_theme_preset(&self.config.theme.preset);
        self.set_theme_preset(next, cx);
    }

    fn handle_webview_event(&mut self, event: WebViewEvent, _cx: &mut Context<Self>) {
        match event {
            WebViewEvent::Ready => {
                self.webview_ready = true;
                self.webview_error = None;
            }
            WebViewEvent::Unavailable(err) => {
                warn!(%err, "WebView2 bridge unavailable");
                self.webview_ready = false;
                self.webview_error = Some(err);
            }
            WebViewEvent::CookiesUpdated(cookie) => {
                if cookie == self.active_cookie {
                    return;
                }
                self.active_cookie = cookie.clone();
                self.ytm_connecting = true;
                self.status_banner = Some(if cookie.is_some() {
                    "Signed in with Google — loading your library...".to_owned()
                } else {
                    "Signed out — switching to anonymous session...".to_owned()
                });
                self.connect_ytm(cookie);
            }
            WebViewEvent::SignInHidden => {
                if self
                    .status_banner
                    .as_deref()
                    .is_some_and(|s| s.contains("sign-in window"))
                {
                    self.status_banner = None;
                }
            }
            WebViewEvent::StreamResolved {
                video_id,
                url,
                user_agent,
                mime_type,
            } => {
                let Some(track) = self.queue.current_track().cloned() else {
                    return;
                };
                if track.video_id != video_id {
                    return;
                }
                let Some(client) = self.ytm.clone() else {
                    self.snapshot.status = PlaybackStatus::Stopped;
                    self.status_banner = Some("YouTube Music client is not ready yet".to_owned());
                    return;
                };
                let tx = self.backend_tx.clone();
                let duration_hint = track.duration;
                self.runtime.spawn(async move {
                    match client
                        .probe_direct_audio_url(&video_id, url.clone(), &user_agent, mime_type.clone())
                        .await
                    {
                        Ok((content_length, initial_bytes, live_response)) => {
                            let _ = tx.send(BackendMsg::StreamReady {
                                video_id,
                                url,
                                user_agent,
                                mime_type,
                                content_length,
                                duration: duration_hint,
                                initial_bytes,
                                live_response,
                            });
                        }
                        Err(err) => {
                            let _ = tx.send(BackendMsg::StreamFailed {
                                video_id,
                                error: err.to_string(),
                            });
                        }
                    }
                });
            }
            WebViewEvent::StreamResolveFailed { video_id, error } => {
                let is_current = self
                    .queue
                    .current_track()
                    .is_some_and(|t| t.video_id == video_id);
                if is_current {
                    self.snapshot.status = PlaybackStatus::Stopped;
                    self.status_banner = Some(format!("Stream error: {error}"));
                }
            }
        }
    }

    pub(crate) fn open_web_sign_in(&mut self, cx: &mut Context<Self>) {
        if self.webview_ready {
            self.webview.show_sign_in();
            self.status_banner = Some("Opening Google sign-in window...".to_owned());
        } else {
            self.select_nav_tab(NavTab::Plugins, cx);
            let fallback = match &self.webview_error {
                Some(err) => format!("WebView2 unavailable ({err}) — use Cookie or OAuth below."),
                None => "WebView2 is still starting — try again in a moment or use Cookie/OAuth below.".to_owned(),
            };
            self.status_banner = Some(fallback);
        }
        cx.notify();
    }

    pub(crate) fn web_sign_out(&mut self, cx: &mut Context<Self>) {
        self.webview.sign_out();
        if !self.webview_ready {
            self.active_cookie = None;
            self.connect_ytm(None);
        }
        self.status_banner = Some("Signing out...".to_owned());
        cx.notify();
    }

    pub(crate) fn apply_cookie_auth(&mut self, cx: &mut Context<Self>) {
        let raw = self.cookie_input.read(cx).text().trim().to_owned();
        let cookie = (!raw.is_empty()).then_some(raw);
        self.active_cookie = cookie.clone();
        self.ytm_connecting = true;
        self.status_banner = Some("Reconnecting YouTube Music session...".to_owned());
        self.connect_ytm(cookie);
        cx.notify();
    }

    pub(crate) fn start_oauth_login(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.ytm.clone() else {
            return;
        };
        let tx = self.backend_tx.clone();
        self.status_banner = Some("Requesting Google device authorization code...".to_owned());
        self.runtime.spawn(async move {
            let res = client.request_oauth_code().await.map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::OAuthCodeReady(res));
        });
        cx.notify();
    }

    pub(crate) fn complete_oauth_login(&mut self, cx: &mut Context<Self>) {
        let (Some(client), Some((oauth_client, code))) =
            (self.ytm.clone(), self.oauth_pending.clone())
        else {
            return;
        };
        let tx = self.backend_tx.clone();
        self.status_banner = Some("Polling Google OAuth2 authorization...".to_owned());
        self.runtime.spawn(async move {
            let res = match client.poll_oauth_token(&oauth_client, &code).await {
                Ok(tokens) => client
                    .sign_in_with_tokens(tokens.clone())
                    .await
                    .map(|_| tokens)
                    .map_err(|e| e.to_string()),
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::OAuthSignedIn(res));
        });
        cx.notify();
    }

    pub(crate) fn save_scrobbler_token(&mut self, cx: &mut Context<Self>) {
        let token = self.scrobble_token_input.read(cx).text().trim().to_owned();
        let entry = self
            .config
            .plugins
            .entry("scrobbler".to_owned())
            .or_default();
        if let Some(obj) = entry.settings.as_object_mut() {
            obj.insert("listenbrainz_token".to_owned(), serde_json::json!(token));
        } else {
            entry.settings = serde_json::json!({ "listenbrainz_token": token });
        }
        self.save_config();
        self.status_banner = Some("Saved ListenBrainz token".to_owned());
        cx.notify();
    }

    pub(crate) fn record_window_bounds(&mut self, window: &Window, force: bool) -> bool {
        if self.mini_mode {
            return false;
        }
        let now_maximized = window.is_maximized();
        let maximized_flipped = now_maximized != self.last_maximized;
        self.last_maximized = now_maximized;

        // Avoid persisting transitional bounds while initial SetWindowPlacement/ShowWindowAsync settles.
        if !force && Instant::now() < self.window_bounds_ready_at {
            return maximized_flipped;
        }

        let (bounds, maximized) = match window.window_bounds() {
            WindowBounds::Windowed(b) => (b, false),
            WindowBounds::Maximized(b) => (b, true),
            WindowBounds::Fullscreen(b) => (b, self.config.window.maximized),
        };
        self.last_maximized = maximized;

        let nx = f32::from(bounds.origin.x);
        let ny = f32::from(bounds.origin.y);
        let nw = f32::from(bounds.size.width).max(640.0);
        let nh = f32::from(bounds.size.height).max(480.0);

        let cur = &self.config.window;
        let changed = cur.x.is_none_or(|ox| (ox - nx).abs() > 0.5)
            || cur.y.is_none_or(|oy| (oy - ny).abs() > 0.5)
            || (cur.width - nw).abs() > 0.5
            || (cur.height - nh).abs() > 0.5
            || cur.maximized != maximized;

        if changed {
            self.config.window.x = Some(nx);
            self.config.window.y = Some(ny);
            self.config.window.width = nw;
            self.config.window.height = nh;
            self.config.window.maximized = maximized;
            self.mark_config_dirty();
        }
        maximized_flipped
    }

    pub(crate) fn flush_config_now(&mut self) {
        self.config_dirty_since = None;
        self.save_config();
    }

    pub(crate) fn toggle_mini_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mini_mode {
            self.record_window_bounds(window, true);
            self.flush_config_now();
            self.mini_mode = true;
            window.resize(size(px(520.0), px(140.0)));
        } else {
            self.mini_mode = false;
            let (w, h) = self.config.window.clamped_size();
            window.resize(size(px(w), px(h)));
        }
        self.menu_open = false;
        self.sync_live_views(cx);
        cx.notify();
    }

    fn save_config(&self) {
        if let Err(err) = self.config.save(&self.config_path) {
            warn!(%err, "failed to save configuration");
        }
    }

    fn action_toggle_play(&mut self, _: &TogglePlayPause, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_play_pause(cx);
    }

    fn action_next(&mut self, _: &NextTrack, _: &mut Window, cx: &mut Context<Self>) {
        self.next_track(cx);
    }

    fn action_prev(&mut self, _: &PrevTrack, _: &mut Window, cx: &mut Context<Self>) {
        self.prev_track(cx);
    }

    fn action_focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.search_input.focus_handle(cx), cx);
    }

    fn action_toggle_mute(&mut self, _: &ToggleMute, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_mute(cx);
    }

    fn action_quit(&mut self, _: &QuitApp, window: &mut Window, cx: &mut Context<Self>) {
        self.record_window_bounds(window, true);
        self.flush_config_now();
        cx.quit();
    }
}

impl Drop for PineappleApp {
    fn drop(&mut self) {
        if self.config_dirty_since.take().is_some() {
            self.save_config();
        }
    }
}

impl Render for PineappleApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;

        let root = div()
            .key_context("PmApp")
            .track_focus(&self.focus_handle(cx))
            .on_action(cx.listener(Self::action_toggle_play))
            .on_action(cx.listener(Self::action_next))
            .on_action(cx.listener(Self::action_prev))
            .on_action(cx.listener(Self::action_focus_search))
            .on_action(cx.listener(Self::action_toggle_mute))
            .on_action(cx.listener(Self::action_quit))
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg)
            .text_color(p.text);

        let body = if self.mini_mode {
            root.child(views::render_mini_player(self, window, cx))
        } else {
            let mut workspace = div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                .bg(p.bg);

            if self.sidebar_collapsed {
                // Collapsed mini-guide floats transparently over the full-bleed 0..right ambient backdrop.
                workspace = workspace
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(views::render_main_content(self, window, cx)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(64.))
                            .left_0()
                            .bottom_0()
                            .w(px(72.))
                            .child(views::render_sidebar(self, cx)),
                    );
            } else {
                workspace = workspace
                    .child(
                        div()
                            .w(px(240.))
                            .h_full()
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .bg(p.sidebar)
                            .child(div().h(px(64.)).flex_shrink_0())
                            .child(views::render_sidebar(self, cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(views::render_main_content(self, window, cx)),
                    );
            }

            workspace = workspace.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(64.))
                    .child(views::render_topbar(self, window, cx)),
            );

            if self.menu_open {
                workspace = workspace.child(deferred(views::render_menu_overlay(self, cx)).with_priority(10));
            }

            root.child(workspace).child(self.player_bar.clone())
        };

        image_cache(self.artwork_cache.clone())
            .size_full()
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{advance_scroll_step, next_wheel_target};

    #[test]
    fn wheel_target_accumulates_same_direction_and_pivots_on_reverse() {
        let first = next_wheel_target(0.0, None, -96.0, -1000.0).unwrap();
        assert_eq!(first, -96.0);

        let stacked = next_wheel_target(-24.0, Some(first), -96.0, -1000.0).unwrap();
        assert_eq!(stacked, -192.0);

        // Reversing direction pivots cleanly from current offset rather than stale momentum.
        let reversed = next_wheel_target(-24.0, Some(stacked), 96.0, -1000.0);
        assert_eq!(reversed, Some(0.0));
    }

    #[test]
    fn wheel_target_clamps_bounds_and_skips_noop() {
        assert_eq!(next_wheel_target(0.0, None, 96.0, -500.0), None);
        assert_eq!(
            next_wheel_target(-450.0, None, -96.0, -500.0),
            Some(-500.0)
        );
    }

    #[test]
    fn scroll_step_converges_exponentially_to_target() {
        let mut y = 0.0;
        let mut active = true;
        for _ in 0..40 {
            if !active {
                break;
            }
            (y, active) = advance_scroll_step(y, -120.0, -800.0, 1.0 / 60.0);
        }
        assert!(!active);
        assert_eq!(y, -120.0);
    }
}
