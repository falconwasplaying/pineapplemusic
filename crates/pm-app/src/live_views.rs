//! Isolated GPUI entities for high-frequency playback progress and spectrum rendering.

use std::time::Duration;

use gpui::{
    Context, Corners, IntoElement, ParentElement, Render, SharedString, Styled, WeakEntity,
    Window, canvas, div, fill, point, px, size,
};
use pm_core::{PlaybackSnapshot, PlaybackStatus, RepeatMode, format_duration};

use crate::app::PineappleApp;
use crate::components::{SliderState, horizontal_slider};
use crate::icons::MaterialIcon;
use crate::state::NavTab;
use crate::theme::ThemePalette;
use crate::views::{artwork, icon_button};

/// Isolated player bar entity so 60 Hz seek/time ticks do not re-render main browse pages.
pub struct PlaybackBarView {
    app: WeakEntity<PineappleApp>,
    snapshot: PlaybackSnapshot,
    palette: ThemePalette,
    lyrics_active: bool,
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
            lyrics_active: false,
            seek_slider: SliderState::new(),
            volume_slider: SliderState::new(),
        }
    }

    pub fn sync(
        &mut self,
        snapshot: PlaybackSnapshot,
        palette: ThemePalette,
        lyrics_active: bool,
        cx: &mut Context<Self>,
    ) {
        self.snapshot = snapshot;
        self.palette = palette;
        self.lyrics_active = lyrics_active;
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
        let artist = track
            .map(|t| t.artists_display())
            .unwrap_or_else(|| "Search or pick a song to start".to_owned());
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
            .h(px(92.))
            .flex_shrink_0()
            .px_5()
            .py_2p5()
            .bg(p.player_bar)
            .border_t_1()
            .border_color(p.border)
            .flex()
            .flex_row()
            .items_center()
            .gap_4()
            .child(
                div()
                    .w(px(260.))
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(artwork(thumb, 54.0, p))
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
                                    .truncate()
                                    .child(SharedString::from(title)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_muted)
                                    .truncate()
                                    .child(SharedString::from(artist)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(icon_button(
                                "bar_shuffle",
                                MaterialIcon::Shuffle,
                                self.snapshot.shuffle,
                                p,
                                |this, _, cx| {
                                    let _ = this.app.update(cx, |app, cx| app.toggle_shuffle(cx));
                                },
                                cx,
                            ))
                            .child(icon_button(
                                "bar_prev",
                                MaterialIcon::SkipPrev,
                                false,
                                p,
                                |this, _, cx| {
                                    let _ = this.app.update(cx, |app, cx| app.prev_track(cx));
                                },
                                cx,
                            ))
                            .child(icon_button(
                                "bar_play",
                                play_icon,
                                true,
                                p,
                                |this, _, cx| {
                                    let _ =
                                        this.app.update(cx, |app, cx| app.toggle_play_pause(cx));
                                },
                                cx,
                            ))
                            .child(icon_button(
                                "bar_next",
                                MaterialIcon::SkipNext,
                                false,
                                p,
                                |this, _, cx| {
                                    let _ = this.app.update(cx, |app, cx| app.next_track(cx));
                                },
                                cx,
                            ))
                            .child(icon_button(
                                "bar_repeat",
                                repeat_icon,
                                self.snapshot.repeat != RepeatMode::Off,
                                p,
                                |this, _, cx| {
                                    let _ = this.app.update(cx, |app, cx| app.cycle_repeat(cx));
                                },
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .w_full()
                            .max_w(px(560.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(40.))
                                    .text_xs()
                                    .text_color(p.text_muted)
                                    .text_right()
                                    .child(SharedString::from(format_duration(
                                        self.snapshot.position,
                                    ))),
                            )
                            .child(div().flex_1().child(horizontal_slider(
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
                            )))
                            .child(
                                div()
                                    .w(px(40.))
                                    .text_xs()
                                    .text_color(p.text_muted)
                                    .child(SharedString::from(
                                        self.snapshot
                                            .duration
                                            .map(format_duration)
                                            .unwrap_or_else(|| "--:--".to_owned()),
                                    )),
                            ),
                    ),
            )
            .child(
                div()
                    .w(px(230.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(icon_button(
                        "bar_mute",
                        if self.snapshot.muted {
                            MaterialIcon::VolumeOff
                        } else {
                            MaterialIcon::VolumeUp
                        },
                        self.snapshot.muted,
                        p,
                        |this, _, cx| {
                            let _ = this.app.update(cx, |app, cx| app.toggle_mute(cx));
                        },
                        cx,
                    ))
                    .child(div().flex_1().child(horizontal_slider(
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
                    .child(icon_button(
                        "bar_lyrics",
                        if self.lyrics_active {
                            MaterialIcon::LyricsFilled
                        } else {
                            MaterialIcon::Lyrics
                        },
                        self.lyrics_active,
                        p,
                        |this, _, cx| {
                            let _ = this
                                .app
                                .update(cx, |app, cx| app.select_nav_tab(NavTab::Lyrics, cx));
                        },
                        cx,
                    )),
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
