//! Isolated GPUI entities for high-frequency playback progress and spectrum rendering.

use std::time::Duration;

use gpui::{
    Context, Corners, CursorStyle, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, WeakEntity, Window, canvas, div, fill, point,
    px, size,
};
use pm_core::{PlaybackSnapshot, PlaybackStatus, RepeatMode, format_duration};

use crate::app::PineappleApp;
use crate::components::{SliderState, horizontal_slider, top_progress_slider};
use crate::icons::MaterialIcon;
use crate::theme::ThemePalette;
use crate::views::{artwork, ghost_icon_btn};

/// Isolated YouTube Music-style `74px` docked player bar with top-edge hairline progress scrubber.
pub struct PlaybackBarView {
    app: WeakEntity<PineappleApp>,
    snapshot: PlaybackSnapshot,
    palette: ThemePalette,
    now_playing_open: bool,
    is_downloading: bool,
    seek_slider: SliderState,
    volume_slider: SliderState,
}

impl PlaybackBarView {
    pub fn new(
        app: WeakEntity<PineappleApp>,
        snapshot: PlaybackSnapshot,
        palette: ThemePalette,
    ) -> Self {
        Self {
            app,
            snapshot,
            palette,
            now_playing_open: false,
            is_downloading: false,
            seek_slider: SliderState::new(),
            volume_slider: SliderState::new(),
        }
    }

    pub fn sync(
        &mut self,
        snapshot: PlaybackSnapshot,
        palette: ThemePalette,
        now_playing_open: bool,
        is_downloading: bool,
        cx: &mut Context<Self>,
    ) {
        self.snapshot = snapshot;
        self.palette = palette;
        self.now_playing_open = now_playing_open;
        self.is_downloading = is_downloading;
        cx.notify();
    }

    pub fn update_progress(
        &mut self,
        position: Duration,
        duration: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        if position != self.snapshot.position || duration != self.snapshot.duration {
            self.snapshot.position = position;
            self.snapshot.duration = duration;
            cx.notify();
        }
    }
}

impl Render for PlaybackBarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let track = self.snapshot.track.as_ref();
        let title = track
            .map(|t| t.title.clone())
            .unwrap_or_else(|| "Nothing playing".to_owned());
        let subtitle = match track {
            Some(t) => match &t.album {
                Some(alb) => format!("{} • {}", t.artists_display(), alb.title),
                None => t.artists_display(),
            },
            None => "Search or pick a song to start".to_owned(),
        };
        let thumb = track.and_then(|t| t.best_thumbnail().map(|th| th.url.as_str()));

        let total_secs = self
            .snapshot
            .duration
            .map(|d| d.as_secs_f32())
            .unwrap_or(0.0);
        let pos_secs = self.snapshot.position.as_secs_f32();
        let progress = if total_secs > 0.0 {
            (pos_secs / total_secs).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let pos_text = format_duration(self.snapshot.position);
        let dur_text = self
            .snapshot
            .duration
            .map(format_duration)
            .unwrap_or_else(|| "0:00".to_owned());

        let play_icon = match self.snapshot.status {
            PlaybackStatus::Playing => MaterialIcon::Pause,
            PlaybackStatus::Loading => MaterialIcon::Refresh,
            PlaybackStatus::Paused | PlaybackStatus::Stopped => MaterialIcon::Play,
        };
        let repeat_icon = match self.snapshot.repeat {
            RepeatMode::One => MaterialIcon::RepeatOne,
            RepeatMode::Off | RepeatMode::All => MaterialIcon::Repeat,
        };

        let app_for_seek = self.app.clone();
        let seek_total = self.snapshot.duration;
        let app_for_vol = self.app.clone();

        div()
            .h(px(74.))
            .flex_shrink_0()
            .bg(p.player_bar)
            .flex()
            .flex_col()
            .child(top_progress_slider(
                "bar_seek_slider",
                self.seek_slider.clone(),
                progress,
                p,
                move |ratio, _, cx| {
                    if let Some(total) = seek_total {
                        let target = total.mul_f32(ratio.clamp(0.0, 1.0));
                        let _ = app_for_seek.update(cx, |app, cx| {
                            app.seek_to(target, cx);
                        });
                    }
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px_3()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .w(px(260.))
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .child(ghost_icon_btn(
                                "bar_prev",
                                MaterialIcon::SkipPrev,
                                22.0,
                                36.0,
                                false,
                                p,
                                |this, _, cx| {
                                    let _ = this.app.update(cx, |app, cx| app.prev_track(cx));
                                },
                                cx,
                            ))
                            .child(ghost_icon_btn(
                                "bar_play",
                                play_icon,
                                30.0,
                                42.0,
                                false,
                                p,
                                |this, _, cx| {
                                    let _ =
                                        this.app.update(cx, |app, cx| app.toggle_play_pause(cx));
                                },
                                cx,
                            ))
                            .child(ghost_icon_btn(
                                "bar_next",
                                MaterialIcon::SkipNext,
                                22.0,
                                36.0,
                                false,
                                p,
                                |this, _, cx| {
                                    let _ = this.app.update(cx, |app, cx| app.next_track(cx));
                                },
                                cx,
                            ))
                            .child(
                                div()
                                    .ml_2()
                                    .text_xs()
                                    .text_color(p.text_muted)
                                    .child(SharedString::from(format!("{pos_text} / {dur_text}"))),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_center()
                            .gap_3()
                            .child(
                                div()
                                    .id("bar_track_open_watch")
                                    .min_w_0()
                                    .max_w(px(460.))
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(move |s| s.bg(p.surface_hover))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let _ = this
                                            .app
                                            .update(cx, |app, cx| app.toggle_now_playing(cx));
                                    }))
                                    .child(artwork(thumb, 40.0, 4.0, p))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(p.text)
                                                    .truncate()
                                                    .child(SharedString::from(title)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(p.text_muted)
                                                    .truncate()
                                                    .child(SharedString::from(subtitle)),
                                            ),
                                    ),
                            )
                            .child(ghost_icon_btn(
                                "bar_radio",
                                MaterialIcon::Radio,
                                18.0,
                                32.0,
                                false,
                                p,
                                |this, _, cx| {
                                    let _ = this
                                        .app
                                        .update(cx, |app, cx| app.fill_radio_from_current(cx));
                                },
                                cx,
                            ))
                            .child(ghost_icon_btn(
                                "bar_download",
                                if self.is_downloading {
                                    MaterialIcon::Refresh
                                } else {
                                    MaterialIcon::Download
                                },
                                18.0,
                                32.0,
                                false,
                                p,
                                |this, _, cx| {
                                    let _ = this
                                        .app
                                        .update(cx, |app, cx| app.download_current_track(cx));
                                },
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .w(px(260.))
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_end()
                            .gap_1()
                            .child(ghost_icon_btn(
                                "bar_mute",
                                if self.snapshot.muted {
                                    MaterialIcon::VolumeOff
                                } else {
                                    MaterialIcon::VolumeUp
                                },
                                19.0,
                                34.0,
                                self.snapshot.muted,
                                p,
                                |this, _, cx| {
                                    let _ = this.app.update(cx, |app, cx| app.toggle_mute(cx));
                                },
                                cx,
                            ))
                            .child(div().w(px(80.)).mr_1().child(horizontal_slider(
                                "bar_volume_slider",
                                self.volume_slider.clone(),
                                if self.snapshot.muted {
                                    0.0
                                } else {
                                    self.snapshot.volume
                                },
                                p,
                                move |ratio, _, cx| {
                                    let _ = app_for_vol.update(cx, |app, cx| {
                                        app.set_volume(ratio, cx);
                                    });
                                },
                            )))
                            .child(ghost_icon_btn(
                                "bar_repeat",
                                repeat_icon,
                                19.0,
                                34.0,
                                self.snapshot.repeat != RepeatMode::Off,
                                p,
                                |this, _, cx| {
                                    let _ = this.app.update(cx, |app, cx| app.cycle_repeat(cx));
                                },
                                cx,
                            ))
                            .child(ghost_icon_btn(
                                "bar_shuffle",
                                MaterialIcon::Shuffle,
                                19.0,
                                34.0,
                                self.snapshot.shuffle,
                                p,
                                |this, _, cx| {
                                    let _ = this.app.update(cx, |app, cx| app.toggle_shuffle(cx));
                                },
                                cx,
                            ))
                            .child(ghost_icon_btn(
                                "bar_watch_toggle",
                                if self.now_playing_open {
                                    MaterialIcon::ArrowDropDown
                                } else {
                                    MaterialIcon::ArrowDropUp
                                },
                                24.0,
                                36.0,
                                self.now_playing_open,
                                p,
                                |this, _, cx| {
                                    let _ =
                                        this.app.update(cx, |app, cx| app.toggle_now_playing(cx));
                                },
                                cx,
                            )),
                    ),
            )
    }
}

/// Canvas-painted 16-band spectrum analyzer isolated from the Equalizer controls form.
pub struct SpectrumView {
    levels: [f32; 16],
    palette: ThemePalette,
}

impl SpectrumView {
    pub fn new(palette: ThemePalette) -> Self {
        Self {
            levels: [0.0; 16],
            palette,
        }
    }

    pub fn update_spectrum(
        &mut self,
        levels: [f32; 16],
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) {
        if levels != self.levels || palette != self.palette {
            self.levels = levels;
            self.palette = palette;
            cx.notify();
        }
    }
}

impl Render for SpectrumView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let levels = self.levels;
        let accent = self.palette.accent;

        div().h(px(96.)).w_full().child(
            canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _| {
                    let count = levels.len() as f32;
                    let gap = px(6.0);
                    let total_gap = gap * (count - 1.0);
                    let bar_w = ((bounds.size.width - total_gap) / count).max(px(2.0));
                    let corners = Corners {
                        top_left: px(3.0),
                        top_right: px(3.0),
                        bottom_right: px(0.0),
                        bottom_left: px(0.0),
                    };

                    for (i, &level) in levels.iter().enumerate() {
                        let pct = level.clamp(0.05, 1.0);
                        let bar_h = (bounds.size.height * pct).max(px(2.0));
                        let x = bounds.left() + (bar_w + gap) * (i as f32);
                        let y = bounds.bottom() - bar_h;
                        let bar_bounds = gpui::Bounds::new(point(x, y), size(bar_w, bar_h));
                        window.paint_quad(fill(bar_bounds, accent).corner_radii(corners));
                    }
                },
            )
            .size_full(),
        )
    }
}
