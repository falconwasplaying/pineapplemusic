//! Native GPUI views styled after `music.youtube.com`: docked chrome, collapsible rail,
//! 3-column Quick Picks, carousel shelves, Explore grid, Watch split drawer, and DSP/Plugin panels.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Context, CursorStyle, Div, ElementId, InteractiveElement,
    IntoElement, ObjectFit, ParentElement, SharedString, SpringAnimation, SpringConfig,
    StatefulInteractiveElement, Styled, StyledImage, Window, WindowControlArea, div, ease_in_out,
    ease_out_quint, img, linear_color_stop, linear_gradient, prelude::FluentBuilder, px, rgb,
    rgba,
};
use pm_core::config::EQ_BAND_FREQUENCIES_HZ;
use pm_core::{
    AlbumSummary, ArtistSummary, BrowseItem, BrowsePage, BrowseShelf, BrowseTarget, PlaybackStatus,
    PlaylistSummary, ShelfLayout, Track,
};

use crate::app::{PineappleApp, ScrollPane};
use crate::components::horizontal_slider;
use crate::icons::{MaterialIcon, material_icon};
use crate::image_cache::optimize_artwork_url;
use crate::state::{DetailPage, EQ_PRESETS, NavTab, WatchTab};
use crate::theme::{THEME_PRESETS, ThemePalette};

const QUICK_SEARCH_TOPICS: &[&str] = &[
    "Podcasts",
    "Workout",
    "Feel good",
    "Energize",
    "Relax",
    "Romance",
    "Party",
    "Commute",
    "Sad",
    "Focus",
    "Sleep",
];

// Critically damped (~200 ms settle) spring matching `music.youtube.com` bar opacity transitions.
fn chrome_fade_spring(visible: bool) -> SpringAnimation<f32> {
    SpringAnimation::new(SpringConfig::new(625.0, 50.0, 1.0))
        .to(if visible { 1.0_f32 } else { 0.0_f32 })
}

fn smooth_reveal<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    dur_ms: u64,
    slide_px: f32,
) -> impl IntoElement {
    el.with_animation(
        id,
        Animation::new(Duration::from_millis(dur_ms)).with_easing(ease_out_quint()),
        move |el, t| {
            let t = t.clamp(0.0, 1.0);
            el.opacity(t).mt(px(slide_px * (1.0 - t)))
        },
    )
}

/// Shared circular ghost icon button container without binding an entity lease.
pub(crate) fn ghost_icon_container(
    id: impl Into<ElementId>,
    icon: MaterialIcon,
    icon_px: f32,
    btn_px: f32,
    active: bool,
    p: ThemePalette,
) -> gpui::Stateful<Div> {
    let fg = if active { p.accent } else { p.text };

    div()
        .id(id)
        .size(px(btn_px))
        .flex_shrink_0()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor(CursorStyle::PointingHand)
        .hover(move |s| s.bg(p.surface_hover))
        .child(material_icon(icon, icon_px, fg))
}

/// Compact circular ghost icon button (no background until hovered), generic across view types.
pub(crate) fn ghost_icon_btn<V: 'static>(
    id: impl Into<ElementId>,
    icon: MaterialIcon,
    icon_px: f32,
    btn_px: f32,
    active: bool,
    p: ThemePalette,
    on_click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> impl IntoElement {
    ghost_icon_container(id, icon, icon_px, btn_px, active, p)
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
}

#[allow(clippy::too_many_arguments)]
fn pill_btn<V: 'static>(
    id: impl Into<ElementId>,
    icon: Option<MaterialIcon>,
    label: Option<SharedString>,
    primary_white: bool,
    active: bool,
    p: ThemePalette,
    on_click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> impl IntoElement {
    let (bg, fg, border) = if primary_white {
        (p.text, p.bg, p.text)
    } else if active {
        (p.accent, rgb(0xffffff), p.accent)
    } else {
        (p.surface, p.text, p.border)
    };

    let mut el = div()
        .id(id)
        .h(px(34.))
        .px(if label.is_some() { px(14.) } else { px(9.) })
        .rounded_full()
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap_1p5()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(fg)
        .cursor(CursorStyle::PointingHand)
        .hover(move |s| {
            if primary_white || active {
                s.opacity(0.88)
            } else {
                s.bg(p.surface_hover)
            }
        })
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)));

    if let Some(ic) = icon {
        el = el.child(material_icon(ic, 16.0, fg));
    }
    if let Some(text) = label {
        el = el.child(text);
    }
    el
}

fn chip_pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    p: ThemePalette,
    on_click: impl Fn(&mut PineappleApp, &mut Window, &mut Context<PineappleApp>) + 'static,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let (bg, fg, border) = if selected {
        (p.text, p.bg, p.text)
    } else {
        (rgba(0xffffff18), p.text, rgba(0xffffff1c))
    };

    div()
        .id(id)
        .h(px(34.))
        .px_3p5()
        .rounded_lg()
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .font_weight(if selected {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::MEDIUM
        })
        .text_color(fg)
        .cursor(CursorStyle::PointingHand)
        .hover(move |s| {
            if selected {
                s.opacity(0.9)
            } else {
                s.bg(rgba(0xffffff28))
            }
        })
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
        .child(label.into())
}

fn carousel_arrow_btn(
    id: impl Into<ElementId>,
    icon: MaterialIcon,
    enabled: bool,
    p: ThemePalette,
    on_click: impl Fn(&mut PineappleApp, &mut Window, &mut Context<PineappleApp>) + 'static,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(32.))
        .rounded_full()
        .border_1()
        .border_color(p.border)
        .flex()
        .items_center()
        .justify_center()
        .when(enabled, |el| {
            el.cursor(CursorStyle::PointingHand)
                .hover(move |s| s.bg(p.surface_hover))
                .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
        })
        .when(!enabled, |el| el.opacity(0.35))
        .child(material_icon(icon, 18.0, p.text))
}

fn artwork_rect(
    url: Option<&str>,
    width_px: f32,
    height_px: f32,
    radius_px: f32,
    p: ThemePalette,
) -> AnyElement {
    let max_dim = width_px.max(height_px).ceil().max(1.0) as u32;
    if let Some(src) = url.filter(|u| !u.is_empty()) {
        let sized = optimize_artwork_url(src, max_dim);
        img(sized)
            .w(px(width_px))
            .h(px(height_px))
            .flex_shrink_0()
            .rounded(px(radius_px))
            .object_fit(ObjectFit::Cover)
            .bg(p.surface_active)
            .into_any_element()
    } else {
        let min_dim = width_px.min(height_px);
        div()
            .w(px(width_px))
            .h(px(height_px))
            .flex_shrink_0()
            .rounded(px(radius_px))
            .bg(p.surface_active)
            .border_1()
            .border_color(p.border)
            .flex()
            .items_center()
            .justify_center()
            .child(material_icon(
                MaterialIcon::MusicNote,
                (min_dim * 0.42).clamp(16.0, 56.0),
                p.text_muted,
            ))
            .into_any_element()
    }
}

pub(crate) fn artwork(url: Option<&str>, size_px: f32, radius_px: f32, p: ThemePalette) -> AnyElement {
    artwork_rect(url, size_px, size_px, radius_px, p)
}

fn section_heading(title: impl Into<SharedString>, p: ThemePalette) -> Div {
    div()
        .text_2xl()
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(p.text)
        .child(title.into())
}

fn shelf_header_with_avatar(
    strapline: Option<&str>,
    strapline_avatar: Option<&str>,
    title: impl Into<SharedString>,
    right_slot: Option<AnyElement>,
    p: ThemePalette,
) -> Div {
    let text_col = div()
        .flex()
        .flex_col()
        .gap_0p5()
        .when_some(strapline.map(|s| s.to_uppercase()), |el, s| {
            el.child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(p.text_muted)
                    .child(SharedString::from(s)),
            )
        })
        .child(section_heading(title, p));

    let left = match strapline_avatar.filter(|u| !u.is_empty()) {
        Some(url) => div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .child(artwork(Some(url), 44.0, 22.0, p))
            .child(text_col),
        None => text_col,
    };

    div()
        .flex()
        .flex_row()
        .items_end()
        .justify_between()
        .gap_4()
        .child(left)
        .when_some(right_slot, |el, right| el.child(right))
}

fn shelf_header(
    strapline: Option<&str>,
    title: impl Into<SharedString>,
    right_slot: Option<AnyElement>,
    p: ThemePalette,
) -> Div {
    shelf_header_with_avatar(strapline, None, title, right_slot, p)
}

#[allow(clippy::too_many_arguments)]
fn render_compact_track_row_custom(
    id_prefix: &str,
    idx: usize,
    track: &Track,
    subtitle_override: Option<&str>,
    is_current: bool,
    is_downloading: bool,
    show_duration: bool,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let play_track = track.clone();
    let queue_track = track.clone();
    let dl_track = track.clone();
    let thumb = track.best_thumbnail().map(|t| t.url.as_str());
    let subtitle = match subtitle_override.filter(|s| !s.is_empty()) {
        Some(exact) => exact.to_owned(),
        None => {
            let mut sub_parts = vec![track.artists_display()];
            if let Some(alb) = &track.album {
                sub_parts.push(alb.title.clone());
            }
            if !show_duration && track.duration.is_some() {
                sub_parts.push(track.duration_display());
            }
            sub_parts.join(" • ")
        }
    };
    let dur = track.duration_display();

    div()
        .id(SharedString::from(format!("{id_prefix}_row_{idx}")))
        .w_full()
        .px_2()
        .py_1p5()
        .rounded_md()
        .bg(if is_current { p.surface_active } else { p.bg })
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .hover(move |s| {
            if is_current {
                s
            } else {
                s.bg(p.surface_hover)
            }
        })
        .child(
            div()
                .id(SharedString::from(format!("{id_prefix}_play_{idx}")))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .cursor(CursorStyle::PointingHand)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.play_track_now(play_track.clone(), cx);
                }))
                .child(artwork(thumb, 44.0, 4.0, p))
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
                                .text_color(if is_current { p.accent } else { p.text })
                                .truncate()
                                .child(SharedString::from(track.title.clone())),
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
        .when(track.is_explicit, |el| {
            el.child(
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(p.surface_active)
                    .text_xs()
                    .text_color(p.text_muted)
                    .child("E"),
            )
        })
        .when(show_duration, |el| {
            el.child(
                div()
                    .w(px(44.))
                    .text_xs()
                    .text_color(p.text_muted)
                    .text_right()
                    .child(SharedString::from(dur)),
            )
        })
        .child(ghost_icon_btn(
            SharedString::from(format!("{id_prefix}_q_{idx}")),
            MaterialIcon::Add,
            18.0,
            30.0,
            false,
            p,
            move |this, _, cx| this.enqueue_track(queue_track.clone(), cx),
            cx,
        ))
        .child(ghost_icon_btn(
            SharedString::from(format!("{id_prefix}_dl_{idx}")),
            if is_downloading {
                MaterialIcon::Refresh
            } else {
                MaterialIcon::Download
            },
            17.0,
            30.0,
            false,
            p,
            move |this, _, cx| this.download_track(dl_track.clone(), cx),
            cx,
        ))
}

#[allow(clippy::too_many_arguments)]
fn render_compact_track_row(
    id_prefix: &str,
    idx: usize,
    track: &Track,
    is_current: bool,
    is_downloading: bool,
    show_duration: bool,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    render_compact_track_row_custom(
        id_prefix,
        idx,
        track,
        None,
        is_current,
        is_downloading,
        show_duration,
        p,
        cx,
    )
}

fn render_track_grid(
    id_prefix: &str,
    tracks: &[Track],
    current_id: Option<&str>,
    app: &PineappleApp,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> Div {
    let mut grid = div().flex().flex_col().gap_1p5();
    let visible: Vec<&Track> = tracks.iter().take(12).collect();

    for (row_idx, chunk) in visible.chunks(3).enumerate() {
        let mut row = div().flex().flex_row().gap_5();
        for (col_idx, track) in chunk.iter().enumerate() {
            let idx = row_idx * 3 + col_idx;
            row = row.child(div().flex_1().min_w_0().child(render_compact_track_row(
                id_prefix,
                idx,
                track,
                current_id == Some(track.video_id.as_str()),
                app.downloading_ids.contains(&track.video_id),
                false,
                p,
                cx,
            )));
        }
        for _ in chunk.len()..3 {
            row = row.child(div().flex_1().min_w_0());
        }
        grid = grid.child(row);
    }
    grid
}

#[allow(clippy::too_many_arguments)]
fn render_shelf_card_sized(
    id: impl Into<ElementId>,
    thumb: Option<&str>,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    circular: bool,
    is_video: bool,
    p: ThemePalette,
    on_click: impl Fn(&mut PineappleApp, &mut Window, &mut Context<PineappleApp>) + 'static,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let art_h = 152.0;
    let art_w = if is_video && !circular { 270.0 } else { 152.0 };
    let radius = if circular { art_h * 0.5 } else { 6.0 };

    div()
        .id(id)
        .w(px(art_w + 12.0))
        .flex_shrink_0()
        .p_1p5()
        .rounded_lg()
        .flex()
        .flex_col()
        .gap_2()
        .cursor(CursorStyle::PointingHand)
        .hover(move |s| s.bg(p.surface))
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
        .child(artwork_rect(thumb, art_w, art_h, radius, p))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .when(circular, |el| el.items_center())
                .child(
                    div()
                        .w_full()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .truncate()
                        .child(title.into()),
                )
                .child(
                    div()
                        .w_full()
                        .text_xs()
                        .text_color(p.text_muted)
                        .truncate()
                        .child(subtitle.into()),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_shelf_card(
    id: impl Into<ElementId>,
    thumb: Option<&str>,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    circular: bool,
    p: ThemePalette,
    on_click: impl Fn(&mut PineappleApp, &mut Window, &mut Context<PineappleApp>) + 'static,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    render_shelf_card_sized(id, thumb, title, subtitle, circular, false, p, on_click, cx)
}

fn render_album_shelf_card(
    id_prefix: &str,
    idx: usize,
    album: &AlbumSummary,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> AnyElement {
    let browse_id = album.browse_id.clone();
    let thumb = album.thumbnails.first().map(|t| t.url.as_str());
    let meta = match (&album.artist, &album.year) {
        (Some(a), Some(y)) => format!("{a} • {y}"),
        (Some(a), None) => a.clone(),
        (None, Some(y)) => y.clone(),
        (None, None) => "Album".to_owned(),
    };
    render_shelf_card(
        SharedString::from(format!("{id_prefix}_alb_{idx}")),
        thumb,
        album.title.clone(),
        meta,
        false,
        p,
        move |this, _, cx| this.open_album(browse_id.clone(), cx),
        cx,
    )
    .into_any_element()
}

fn render_playlist_shelf_card(
    id_prefix: &str,
    idx: usize,
    playlist: &PlaylistSummary,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> AnyElement {
    let browse_id = playlist.browse_id.clone();
    let thumb = playlist.thumbnails.first().map(|t| t.url.as_str());
    let subtitle = playlist
        .author
        .clone()
        .or_else(|| playlist.track_count.clone())
        .unwrap_or_else(|| "Playlist".to_owned());
    render_shelf_card(
        SharedString::from(format!("{id_prefix}_pl_{idx}")),
        thumb,
        playlist.title.clone(),
        subtitle,
        false,
        p,
        move |this, _, cx| this.open_playlist(browse_id.clone(), cx),
        cx,
    )
    .into_any_element()
}

fn render_artist_shelf_card(
    idx: usize,
    artist: &ArtistSummary,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> AnyElement {
    let browse_id = artist.browse_id.clone();
    let thumb = artist.thumbnails.first().map(|t| t.url.as_str());
    let subtitle = artist
        .subscribers
        .clone()
        .unwrap_or_else(|| "Artist".to_owned());
    render_shelf_card(
        SharedString::from(format!("artist_card_{idx}")),
        thumb,
        artist.name.clone(),
        subtitle,
        true,
        p,
        move |this, _, cx| this.open_artist(browse_id.clone(), cx),
        cx,
    )
    .into_any_element()
}

fn render_carousel_shelf(
    app: &PineappleApp,
    shelf_key: &str,
    strapline: Option<&str>,
    title: impl Into<SharedString>,
    cards: Vec<AnyElement>,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> Div {
    render_carousel_shelf_with_action(app, shelf_key, strapline, title, None, cards, p, cx)
}

#[allow(clippy::too_many_arguments)]
fn render_carousel_shelf_with_action(
    app: &PineappleApp,
    shelf_key: &str,
    strapline: Option<&str>,
    title: impl Into<SharedString>,
    extra_action: Option<AnyElement>,
    cards: Vec<AnyElement>,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> Div {
    render_carousel_shelf_full(
        app,
        shelf_key,
        strapline,
        None,
        title,
        extra_action,
        cards,
        p,
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_carousel_shelf_full(
    app: &PineappleApp,
    shelf_key: &str,
    strapline: Option<&str>,
    strapline_avatar: Option<&str>,
    title: impl Into<SharedString>,
    extra_action: Option<AnyElement>,
    cards: Vec<AnyElement>,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> Div {
    let page_size: usize = if app.sidebar_collapsed { 6 } else { 5 };
    let total = cards.len();
    let offset = app
        .shelf_offsets
        .get(shelf_key)
        .copied()
        .unwrap_or(0)
        .min(total.saturating_sub(page_size));
    let can_prev = offset > 0;
    let can_next = offset + page_size < total;

    let key_prev = shelf_key.to_owned();
    let key_next = shelf_key.to_owned();
    let arrows = (total > page_size).then(|| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(carousel_arrow_btn(
                SharedString::from(format!("shelf_prev_{shelf_key}")),
                MaterialIcon::ChevronLeft,
                can_prev,
                p,
                move |this, _, cx| {
                    this.page_shelf(key_prev.clone(), -(page_size as isize), total, page_size, cx)
                },
                cx,
            ))
            .child(carousel_arrow_btn(
                SharedString::from(format!("shelf_next_{shelf_key}")),
                MaterialIcon::ChevronRight,
                can_next,
                p,
                move |this, _, cx| {
                    this.page_shelf(key_next.clone(), page_size as isize, total, page_size, cx)
                },
                cx,
            ))
            .into_any_element()
    });
    let controls = match (extra_action, arrows) {
        (Some(act), Some(arr)) => Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .child(act)
                .child(arr)
                .into_any_element(),
        ),
        (Some(act), None) => Some(act),
        (None, Some(arr)) => Some(arr),
        (None, None) => None,
    };

    let visible_cards = cards.into_iter().skip(offset).take(page_size);
    let strip = div()
        .flex()
        .flex_row()
        .gap_3()
        .overflow_hidden()
        .children(visible_cards);
    let card_row: AnyElement = if app.shelf_offsets.contains_key(shelf_key) {
        strip
            .with_animation(
                SharedString::from(format!("shelf_cards_{shelf_key}_{offset}")),
                Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
                |el, t| el.opacity(0.25 + 0.75 * t.clamp(0.0, 1.0)),
            )
            .into_any_element()
    } else {
        strip.into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(shelf_header_with_avatar(
            strapline,
            strapline_avatar,
            title,
            controls,
            p,
        ))
        .child(card_row)
}

fn window_caption_btn(
    id: impl Into<ElementId>,
    icon: MaterialIcon,
    icon_px: f32,
    width_px: f32,
    area: WindowControlArea,
    hover_bg: gpui::Rgba,
    p: ThemePalette,
) -> impl IntoElement {
    div()
        .id(id)
        .w(px(width_px))
        .h(px(36.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor(CursorStyle::Arrow)
        .hover(move |s| s.bg(hover_bg))
        .window_control_area(area)
        .child(material_icon(icon, icon_px, p.text))
}

/// Top `64px` custom client titlebar & YouTube Music header: transparent unscrolled, `#030303` + hairline when scrolled.
pub fn render_topbar(
    app: &PineappleApp,
    window: &Window,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let p = app.palette;
    let is_authed = app.ytm.as_ref().is_some_and(|y| y.is_authenticated());
    let collapsed = app.sidebar_collapsed;
    let solid_topbar = app.header_scrolled || app.now_playing_open;
    let brand_w = if collapsed { 160.0 } else { 240.0 };
    let search_pad_left = if collapsed { 8.0 } else { 48.0 };
    let is_maximized = window.is_maximized() || app.last_maximized;

    div()
        .relative()
        .h(px(64.))
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .when(!collapsed, |el| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .bottom_0()
                    .w(px(240.))
                    .bg(p.sidebar),
            )
        })
        .child(
            div()
                .id("topbar_bg_layer")
                .absolute()
                .inset_0()
                .bg(p.bg)
                .border_b_1()
                .border_color(p.border)
                .with_spring(
                    "topbar_bg_fade",
                    chrome_fade_spring(solid_topbar),
                    |el, opacity| el.opacity(opacity.clamp(0.0, 1.0)),
                ),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right(px(140.))
                .h(px(10.))
                .window_control_area(WindowControlArea::Drag),
        )
        .child(
            div()
                .w(px(brand_w))
                .h_full()
                .flex_shrink_0()
                .pl(px(16.))
                .flex()
                .flex_row()
                .items_center()
                .child(ghost_icon_btn(
                    "topbar_menu",
                    MaterialIcon::Menu,
                    22.0,
                    40.0,
                    false,
                    p,
                    |this, _, cx| this.toggle_sidebar(cx),
                    cx,
                ))
                .child(
                    div()
                        .w(px(12.))
                        .h_full()
                        .flex_shrink_0()
                        .window_control_area(WindowControlArea::Drag),
                )
                .child(
                    div()
                        .id("topbar_brand")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .cursor(CursorStyle::PointingHand)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_nav_tab(NavTab::Home, cx);
                        }))
                        .child(
                            div()
                                .size(px(26.))
                                .rounded_full()
                                .bg(p.accent)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(material_icon(MaterialIcon::Play, 15.0, rgb(0xffffff))),
                        )
                        .child(
                            div()
                                .text_lg()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(p.text)
                                .child("Music"),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .window_control_area(WindowControlArea::Drag),
                ),
        )
        .child(
            div()
                .w(px(search_pad_left))
                .h_full()
                .flex_shrink_0()
                .window_control_area(WindowControlArea::Drag),
        )
        .child(
            div()
                .w(px(480.))
                .flex_shrink_1()
                .min_w(px(180.))
                .h(px(40.))
                .px_3p5()
                .rounded_lg()
                .bg(rgba(0xffffff16))
                .border_1()
                .border_color(rgba(0xffffff20))
                .flex()
                .flex_row()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .id("topbar_search_icon")
                        .cursor(CursorStyle::PointingHand)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let query = this.search_input.read(cx).text().to_owned();
                            this.submit_search(query, cx);
                        }))
                        .child(material_icon(
                            if app.is_searching {
                                MaterialIcon::Refresh
                            } else {
                                MaterialIcon::Search
                            },
                            18.0,
                            p.text_muted,
                        )),
                )
                .child(div().flex_1().min_w_0().child(app.search_input.clone())),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(12.))
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
        .child(
            div()
                .pr_2()
                .h_full()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(ghost_icon_btn(
                    "topbar_eq",
                    MaterialIcon::Equalizer,
                    20.0,
                    38.0,
                    !app.now_playing_open
                        && app.detail_page.is_none()
                        && app.nav_tab == NavTab::Equalizer,
                    p,
                    |this, _, cx| this.select_nav_tab(NavTab::Equalizer, cx),
                    cx,
                ))
                .child(ghost_icon_btn(
                    "topbar_more",
                    MaterialIcon::MoreVert,
                    20.0,
                    38.0,
                    app.menu_open,
                    p,
                    |this, _, cx| this.toggle_menu(cx),
                    cx,
                ))
                .child(pill_btn(
                    "topbar_account",
                    if is_authed {
                        Some(MaterialIcon::Person)
                    } else {
                        None
                    },
                    Some(SharedString::from(if is_authed {
                        "Signed in"
                    } else {
                        "Sign in"
                    })),
                    !is_authed,
                    false,
                    p,
                    |this, _, cx| {
                        if this.ytm.as_ref().is_some_and(|c| c.is_authenticated()) {
                            this.select_nav_tab(NavTab::Plugins, cx);
                        } else {
                            this.open_web_sign_in(cx);
                        }
                    },
                    cx,
                )),
        )
        .child(
            div()
                .h_full()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_start()
                .child(window_caption_btn(
                    "win_btn_min",
                    MaterialIcon::WindowMinimize,
                    16.0,
                    44.0,
                    WindowControlArea::Min,
                    rgba(0xffffff1a),
                    p,
                ))
                .child(window_caption_btn(
                    "win_btn_max",
                    if is_maximized {
                        MaterialIcon::WindowRestore
                    } else {
                        MaterialIcon::WindowMaximize
                    },
                    14.0,
                    44.0,
                    WindowControlArea::Max,
                    rgba(0xffffff1a),
                    p,
                ))
                .child(window_caption_btn(
                    "win_btn_close",
                    MaterialIcon::Close,
                    16.0,
                    46.0,
                    WindowControlArea::Close,
                    rgb(0xe81123),
                    p,
                )),
        )
}

fn render_collapsed_tile(
    id: impl Into<ElementId>,
    icon: MaterialIcon,
    label: &'static str,
    active: bool,
    p: ThemePalette,
    on_click: impl Fn(&mut PineappleApp, &mut Window, &mut Context<PineappleApp>) + 'static,
    cx: &mut Context<PineappleApp>,
) -> AnyElement {
    div()
        .id(id)
        .w(px(60.))
        .py_2p5()
        .rounded_lg()
        .bg(if active {
            rgba(0xffffff14)
        } else {
            rgba(0x00000000)
        })
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_1()
        .cursor(CursorStyle::PointingHand)
        .hover(move |s| if active { s } else { s.bg(rgba(0xffffff0e)) })
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
        .child(material_icon(icon, 20.0, p.text))
        .child(div().text_xs().text_color(p.text).child(label))
        .into_any_element()
}

fn render_sidebar_row(
    tab: NavTab,
    active: bool,
    collapsed: bool,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> AnyElement {
    if collapsed {
        return render_collapsed_tile(
            SharedString::from(format!("nav_{}", tab.id_key())),
            tab.icon(active),
            tab.short_label(),
            active,
            p,
            move |this, _, cx| this.select_nav_tab(tab, cx),
            cx,
        );
    }

    div()
        .id(SharedString::from(format!("nav_{}", tab.id_key())))
        .h(px(46.))
        .px_3p5()
        .rounded_lg()
        .bg(if active {
            rgba(0xffffff16)
        } else {
            rgba(0x00000000)
        })
        .flex()
        .flex_row()
        .items_center()
        .gap_4()
        .cursor(CursorStyle::PointingHand)
        .hover(move |s| if active { s } else { s.bg(rgba(0xffffff0c)) })
        .on_click(cx.listener(move |this, _, _, cx| this.select_nav_tab(tab, cx)))
        .child(material_icon(tab.icon(active), 20.0, p.text))
        .child(
            div()
                .text_sm()
                .font_weight(if active {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::MEDIUM
                })
                .text_color(p.text)
                .child(tab.label()),
        )
        .into_any_element()
}

/// Collapsible YouTube Music sidebar (`240px` bordered guide or `72px` borderless mini rail).
pub fn render_sidebar(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let collapsed = app.sidebar_collapsed;
    let is_authed = app.ytm.as_ref().is_some_and(|y| y.is_authenticated());

    let mut primary_list = div().flex().flex_col().gap_0p5();
    if collapsed {
        primary_list = primary_list.items_center();
    }
    for tab in NavTab::PRIMARY {
        let active = !app.now_playing_open && app.detail_page.is_none() && app.nav_tab == tab;
        primary_list = primary_list.child(render_sidebar_row(tab, active, collapsed, p, cx));
    }

    if collapsed {
        let solid_rail = app.header_scrolled || app.now_playing_open;
        return div()
            .relative()
            .size_full()
            .px(px(6.))
            .py_2()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .child(
                div()
                    .id("sidebar_bg_layer")
                    .absolute()
                    .inset_0()
                    .bg(p.sidebar)
                    .border_r_1()
                    .border_color(p.border)
                    .with_spring(
                        "sidebar_bg_fade",
                        chrome_fade_spring(solid_rail),
                        |el, opacity| el.opacity(opacity.clamp(0.0, 1.0)),
                    ),
            )
            .child(primary_list)
            .child(render_collapsed_tile(
                "nav_collapsed_signin",
                MaterialIcon::Person,
                if is_authed { "Account" } else { "Sign in" },
                !app.now_playing_open
                    && app.detail_page.is_none()
                    && app.nav_tab == NavTab::Plugins,
                p,
                |this, _, cx| {
                    if this.ytm.as_ref().is_some_and(|c| c.is_authenticated()) {
                        this.select_nav_tab(NavTab::Plugins, cx);
                    } else {
                        this.open_web_sign_in(cx);
                    }
                },
                cx,
            ))
            .into_any_element();
    }

    div()
        .w(px(240.))
        .flex_1()
        .min_h_0()
        .bg(p.sidebar)
        .border_r_1()
        .border_color(p.border)
        .px_3()
        .py_2()
        .flex()
        .flex_col()
        .child(primary_list)
        .child(div().my_5().mx_2().h(px(1.)).bg(p.border))
        .child(
            div()
                .px_2()
                .flex()
                .flex_col()
                .gap_3()
                .when(!is_authed, |el| {
                    el.child(
                        div()
                            .id("sidebar_signin")
                            .w_full()
                            .h(px(36.))
                            .rounded_full()
                            .bg(rgba(0xffffff16))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(rgba(0xffffff24)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_web_sign_in(cx);
                            }))
                            .child("Sign in"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child("Sign in to create & share playlists, get personalized recommendations, and more."),
                    )
                })
                .when(is_authed, |el| {
                    el.child(
                        div()
                            .id("sidebar_account_status")
                            .w_full()
                            .h(px(36.))
                            .px_3()
                            .rounded_full()
                            .bg(rgba(0xffffff14))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(rgba(0xffffff22)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.select_nav_tab(NavTab::Plugins, cx);
                            }))
                            .child(material_icon(MaterialIcon::Check, 15.0, p.success))
                            .child("Signed in"),
                    )
                }),
        )
        .into_any_element()
}

fn render_menu_item_row(
    id: impl Into<ElementId>,
    icon: MaterialIcon,
    label: impl Into<SharedString>,
    active: bool,
    p: ThemePalette,
    on_click: impl Fn(&mut PineappleApp, &mut Window, &mut Context<PineappleApp>) + 'static,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    div()
        .id(id)
        .w_full()
        .h(px(38.))
        .px_3p5()
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .text_sm()
        .text_color(if active { p.accent } else { p.text })
        .cursor(CursorStyle::PointingHand)
        .hover(|s| s.bg(rgba(0xffffff12)))
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
        .child(material_icon(
            icon,
            18.0,
            if active { p.accent } else { p.text_muted },
        ))
        .child(div().flex_1().truncate().child(label.into()))
}

/// Floating `⋮` overflow menu anchored under the topbar for Queue, Lyrics, Downloads, EQ, Settings, Theme, and Mini Player.
pub fn render_menu_overlay(
    app: &PineappleApp,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let p = app.palette;
    let mut card = div()
        .id("overflow_menu_card")
        .absolute()
        .top(px(58.))
        .right(px(152.))
        .w(px(244.))
        .py_2()
        .rounded_xl()
        .bg(p.player_bar)
        .border_1()
        .border_color(p.border)
        .shadow_lg()
        .flex()
        .flex_col()
        .on_click(|_, _, _| {});

    for tab in NavTab::OVERFLOW_MENU {
        let active = !app.now_playing_open && app.detail_page.is_none() && app.nav_tab == tab;
        card = card.child(render_menu_item_row(
            SharedString::from(format!("menu_tab_{}", tab.id_key())),
            tab.icon(active),
            tab.label(),
            active,
            p,
            move |this, _, cx| this.select_nav_tab(tab, cx),
            cx,
        ));
    }

    card = card
        .child(div().my_1().mx_3().h(px(1.)).bg(p.border))
        .child(render_menu_item_row(
            "menu_mini_player",
            MaterialIcon::MiniPlayer,
            "Mini Player",
            false,
            p,
            |this, window, cx| this.toggle_mini_mode(window, cx),
            cx,
        ))
        .child(render_menu_item_row(
            "menu_cycle_theme",
            MaterialIcon::Palette,
            format!("Theme: {}", app.config.theme.preset),
            false,
            p,
            |this, _, cx| this.cycle_theme(cx),
            cx,
        ))
        .child(render_menu_item_row(
            "menu_refresh_feed",
            MaterialIcon::Refresh,
            "Refresh Feed",
            false,
            p,
            |this, _, cx| {
                this.close_menu(cx);
                this.load_home();
                this.load_explore();
                cx.notify();
            },
            cx,
        ));

    let card = card.with_animation(
        ("overflow_menu_pop", app.menu_transition_gen),
        Animation::new(Duration::from_millis(140)).with_easing(ease_out_quint()),
        |el, t| {
            let t = t.clamp(0.0, 1.0);
            el.top(px(50.0 + 8.0 * t)).opacity(t)
        },
    );

    div()
        .id("overflow_menu_backdrop")
        .absolute()
        .inset_0()
        .on_click(cx.listener(|this, _, _, cx| this.close_menu(cx)))
        .child(card)
}

fn render_ambient_layer(
    anim_key: impl Into<SharedString>,
    source: impl Into<gpui::ImageSource>,
    bg_h: f32,
    scrim_h: f32,
    p: ThemePalette,
) -> AnyElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(scrim_h))
        .overflow_hidden()
        .child(
            img(source)
                .w_full()
                .h(px(bg_h))
                .object_fit(ObjectFit::Cover),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(rgba(0x00000099), 0.0),
                    linear_color_stop(p.bg, 1.0),
                )),
        )
        .with_animation(
            anim_key.into(),
            Animation::new(Duration::from_millis(280)).with_easing(ease_in_out),
            |el, t| el.opacity(t.clamp(0.0, 1.0)),
        )
        .into_any_element()
}

fn render_ambient_backdrop(app: &PineappleApp, vh: f32, p: ThemePalette) -> Option<AnyElement> {
    let bg_h = (vh * 0.49).max(300.0);
    let home_scrim_h = (vh * 0.50).max(bg_h + 4.0);

    if let Some(detail) = &app.detail_page {
        match detail {
            DetailPage::Album(album) => {
                let target_url = album
                    .background_url
                    .as_deref()
                    .or_else(|| album.summary.thumbnails.first().map(|t| t.url.as_str()))?;
                let (_, blurred) = app
                    .blurred_cover_bg
                    .as_ref()
                    .filter(|(u, _)| u == target_url)?;
                return Some(render_ambient_layer(
                    format!("ambient_album:{target_url}"),
                    blurred.clone(),
                    bg_h,
                    vh.max(bg_h + 4.0),
                    p,
                ));
            }
            DetailPage::Playlist(playlist) => {
                let target_url = playlist
                    .background_url
                    .as_deref()
                    .or_else(|| playlist.summary.thumbnails.first().map(|t| t.url.as_str()))?;
                let (_, blurred) = app
                    .blurred_cover_bg
                    .as_ref()
                    .filter(|(u, _)| u == target_url)?;
                return Some(render_ambient_layer(
                    format!("ambient_playlist:{target_url}"),
                    blurred.clone(),
                    bg_h,
                    vh.max(bg_h + 4.0),
                    p,
                ));
            }
            DetailPage::Artist(artist) => {
                let url = artist.background_url.as_deref()?;
                return Some(render_ambient_layer(
                    format!("ambient_artist:{url}"),
                    optimize_artwork_url(url, 320),
                    bg_h,
                    home_scrim_h,
                    p,
                ));
            }
            DetailPage::Browse(page) => {
                let url = page.background_url.as_deref()?;
                return Some(render_ambient_layer(
                    format!("ambient_browse:{url}"),
                    optimize_artwork_url(url, 320),
                    bg_h,
                    home_scrim_h,
                    p,
                ));
            }
        }
    }

    if app.nav_tab == NavTab::Home {
        if let Some(url) = app.home_background_url.as_deref() {
            return Some(render_ambient_layer(
                format!("ambient_home:{url}"),
                optimize_artwork_url(url, 320),
                bg_h,
                home_scrim_h,
                p,
            ));
        }
    }

    None
}

pub fn render_main_content(
    app: &PineappleApp,
    window: &Window,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let p = app.palette;

    if app.now_playing_open {
        return render_now_playing_page(app, cx).into_any_element();
    }

    let viewport_size = window.viewport_size();
    let vw = f32::from(viewport_size.width).max(640.0);
    let vh = f32::from(viewport_size.height).max(600.0);
    let ambient = render_ambient_backdrop(app, vh, p);

    let body = if let Some(detail) = &app.detail_page {
        render_detail_page(app, detail, vw, cx).into_any_element()
    } else {
        match app.nav_tab {
            NavTab::Home => render_home_page(app, vw, cx).into_any_element(),
            NavTab::Explore => render_explore_page(app, vw, cx).into_any_element(),
            NavTab::Library => render_library_page(app, cx).into_any_element(),
            NavTab::Search => render_search_page(app, cx).into_any_element(),
            NavTab::Queue => render_queue_page(app, cx).into_any_element(),
            NavTab::Lyrics => render_lyrics_page(app, cx).into_any_element(),
            NavTab::Downloads => render_downloads_page(app, cx).into_any_element(),
            NavTab::Equalizer => render_equalizer_page(app, cx).into_any_element(),
            NavTab::Plugins => render_plugins_page(app, cx).into_any_element(),
        }
    };

    // Collapsed mini-guide floats over full-width scroll surface, so add 72 + 96 = 168px left padding.
    let (pad_left, pad_right) = if app.sidebar_collapsed {
        (168.0, 56.0)
    } else {
        (48.0, 48.0)
    };

    div()
        .id("main_scroll_pane")
        .relative()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&app.main_scroll.handle)
        .on_scroll(cx.listener(|this, ev, window, cx| {
            this.on_pane_scroll(ScrollPane::Main, ev, window, cx);
        }))
        .pt(px(82.))
        .pb_10()
        .pl(px(pad_left))
        .pr(px(pad_right))
        .bg(p.bg)
        .when_some(ambient, |el, layer| el.child(layer))
        .when_some(app.status_banner.clone(), |el, banner| {
            let banner_id = SharedString::from(format!("status_banner:{banner}"));
            el.child(
                div()
                    .mb_5()
                    .px_4()
                    .py_2()
                    .rounded_lg()
                    .bg(rgba(0xffffff12))
                    .border_1()
                    .border_color(p.border)
                    .text_xs()
                    .text_color(p.text)
                    .child(SharedString::from(banner))
                    .with_animation(
                        banner_id,
                        Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
                        |el, t| {
                            let t = t.clamp(0.0, 1.0);
                            el.opacity(t).mt(px(4.0 * (1.0 - t)))
                        },
                    ),
            )
        })
        .child(smooth_reveal(
            div().child(body),
            ("main_body_anim", app.view_transition_gen),
            170,
            8.0,
        ))
        .into_any_element()
}

fn map_nav_icon(icon_type: Option<&str>) -> Option<MaterialIcon> {
    match icon_type? {
        "NEW_RELEASE" | "NEW_RELEASES" | "RELEASE" => Some(MaterialIcon::NewReleases),
        "TRENDING_UP" | "CHART" | "CHARTS" | "ANALYTICS" => Some(MaterialIcon::TrendingUp),
        "MOOD" | "SENTIMENT_SATISFIED" | "MUSIC_SHUFFLE" => Some(MaterialIcon::Mood),
        "PODCASTS" | "PODCAST" | "RADIO" => Some(MaterialIcon::Radio),
        "LIBRARY_MUSIC" => Some(MaterialIcon::LibraryMusic),
        _ => None,
    }
}

fn render_browse_item_card(
    id_prefix: &str,
    idx: usize,
    item: &BrowseItem,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> Option<AnyElement> {
    match item {
        BrowseItem::Card {
            title,
            subtitle,
            target,
            thumbnails,
            is_artist,
            is_video,
            ..
        } => {
            let thumb = thumbnails.first().map(|t| t.url.as_str());
            let target_owned = target.clone();
            let title_owned = title.clone();
            let subtitle_owned = subtitle.clone();
            let thumbs_owned = thumbnails.clone();
            Some(
                render_shelf_card_sized(
                    SharedString::from(format!("{id_prefix}_card_{idx}")),
                    thumb,
                    title.clone(),
                    subtitle.clone(),
                    *is_artist,
                    *is_video,
                    p,
                    move |this, _, cx| match &target_owned {
                        BrowseTarget::Video { video_id, .. } => this.play_browse_card(
                            video_id.clone(),
                            title_owned.clone(),
                            subtitle_owned.clone(),
                            thumbs_owned.clone(),
                            cx,
                        ),
                        other => this.open_browse_target(other.clone(), cx),
                    },
                    cx,
                )
                .into_any_element(),
            )
        }
        BrowseItem::Track {
            track,
            subtitle,
            is_video,
            ..
        } => {
            let thumb = track.best_thumbnail().map(|t| t.url.as_str());
            let play_track = track.clone();
            Some(
                render_shelf_card_sized(
                    SharedString::from(format!("{id_prefix}_trkcard_{idx}")),
                    thumb,
                    track.title.clone(),
                    subtitle.clone(),
                    false,
                    *is_video,
                    p,
                    move |this, _, cx| this.play_track_now(play_track.clone(), cx),
                    cx,
                )
                .into_any_element(),
            )
        }
        BrowseItem::NavButton { .. } => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_speed_dial_tile(
    id_prefix: &str,
    idx: usize,
    item: &BrowseItem,
    tile_px: f32,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> Option<AnyElement> {
    let (title, thumb, is_explicit, is_collection, click_kind): (
        String,
        Option<String>,
        bool,
        bool,
        Option<(BrowseTarget, String, Vec<pm_core::Thumbnail>)>,
    ) = match item {
        BrowseItem::Card {
            title,
            subtitle,
            target,
            thumbnails,
            is_explicit,
            show_chevron,
            ..
        } => {
            let is_coll = *show_chevron
                || matches!(
                    target,
                    BrowseTarget::Album { .. }
                        | BrowseTarget::Playlist { .. }
                        | BrowseTarget::WatchPlaylist { .. }
                );
            (
                title.clone(),
                thumbnails.first().map(|t| t.url.clone()),
                *is_explicit,
                is_coll,
                Some((target.clone(), subtitle.clone(), thumbnails.clone())),
            )
        }
        BrowseItem::Track {
            track, subtitle, ..
        } => (
            track.title.clone(),
            track.best_thumbnail().map(|t| t.url.clone()),
            track.is_explicit,
            false,
            Some((
                BrowseTarget::Video {
                    video_id: track.video_id.clone(),
                    playlist_id: None,
                },
                subtitle.clone(),
                track.thumbnails.clone(),
            )),
        ),
        BrowseItem::NavButton { .. } => return None,
    };

    let (target, subtitle, thumbs) = click_kind?;
    let group_name: SharedString = SharedString::from(format!("{id_prefix}_sd_grp_{idx}"));
    let scrim_h = (tile_px * 0.48).round();
    let title_for_click = title.clone();

    let cover: AnyElement = match thumb.as_deref().filter(|u| !u.is_empty()) {
        Some(url) => img(optimize_artwork_url(url, tile_px.ceil().max(1.0) as u32))
            .size(px(tile_px))
            .object_fit(ObjectFit::Cover)
            .bg(p.surface_active)
            .into_any_element(),
        None => div()
            .size(px(tile_px))
            .bg(p.surface_active)
            .flex()
            .items_center()
            .justify_center()
            .child(material_icon(
                MaterialIcon::MusicNote,
                (tile_px * 0.34).clamp(24.0, 56.0),
                p.text_muted,
            ))
            .into_any_element(),
    };

    let hover_overlay: AnyElement = if is_collection {
        div()
            .absolute()
            .inset_0()
            .bg(rgba(0x0000002e))
            .opacity(0.0)
            .group_hover(group_name.clone(), |s| s.opacity(1.0))
            .child(
                div()
                    .absolute()
                    .right(px(10.))
                    .bottom(px(34.))
                    .size(px(36.))
                    .rounded_full()
                    .bg(rgba(0x000000cc))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(material_icon(MaterialIcon::Play, 20.0, rgb(0xffffff))),
            )
            .into_any_element()
    } else {
        div()
            .absolute()
            .inset_0()
            .bg(rgba(0x00000073))
            .flex()
            .items_center()
            .justify_center()
            .opacity(0.0)
            .group_hover(group_name.clone(), |s| s.opacity(1.0))
            .child(material_icon(MaterialIcon::Play, 48.0, rgb(0xffffff)))
            .into_any_element()
    };

    Some(
        div()
            .id(SharedString::from(format!("{id_prefix}_sd_{idx}")))
            .group(group_name)
            .relative()
            .size(px(tile_px))
            .flex_shrink_0()
            .rounded_lg()
            .overflow_hidden()
            .cursor(CursorStyle::PointingHand)
            .on_click(cx.listener(move |this, _, _, cx| match &target {
                BrowseTarget::Video { video_id, .. } => this.play_browse_card(
                    video_id.clone(),
                    title_for_click.clone(),
                    subtitle.clone(),
                    thumbs.clone(),
                    cx,
                ),
                other => this.open_browse_target(other.clone(), cx),
            }))
            .child(cover)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(scrim_h))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(rgba(0x00000000), 0.0),
                        linear_color_stop(rgba(0x000000cc), 1.0),
                    )),
            )
            .child(hover_overlay)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .px(px(10.))
                    .pb(px(9.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_0p5()
                            .child(
                                div()
                                    .min_w_0()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(0xffffff))
                                    .truncate()
                                    .child(SharedString::from(title)),
                            )
                            .when(is_collection, |el| {
                                el.child(material_icon(
                                    MaterialIcon::ChevronRight,
                                    16.0,
                                    rgb(0xffffff),
                                ))
                            }),
                    )
                    .when(is_explicit, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .px_1()
                                .py_0p5()
                                .rounded_sm()
                                .bg(rgba(0xffffff30))
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb(0xffffff))
                                .child("E"),
                        )
                    }),
            )
            .into_any_element(),
    )
}

#[allow(clippy::too_many_arguments)]
fn render_browse_shelf(
    app: &PineappleApp,
    prefix: &str,
    sec_idx: usize,
    shelf: &BrowseShelf,
    current_id: Option<&str>,
    viewport_w: f32,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> AnyElement {
    let shelf_key = format!("{prefix}_shelf_{sec_idx}");
    let title_str = shelf.title.clone().unwrap_or_default();

    let header_action: Option<AnyElement> = if let Some(action) = &shelf.action {
        let target = action.target.clone();
        Some(
            pill_btn(
                SharedString::from(format!("{shelf_key}_action")),
                None,
                Some(SharedString::from(action.label.clone())),
                false,
                false,
                p,
                move |this, _, cx| this.open_browse_target(target.clone(), cx),
                cx,
            )
            .into_any_element(),
        )
    } else {
        let shelf_tracks: Vec<Track> = shelf
            .items
            .iter()
            .filter_map(|it| match it {
                BrowseItem::Track { track, .. } => Some(track.clone()),
                _ => None,
            })
            .collect();
        if shelf_tracks.len() >= 2 && !matches!(shelf.layout, ShelfLayout::NavigationGrid) {
            Some(
                pill_btn(
                    SharedString::from(format!("{shelf_key}_play_all")),
                    None,
                    Some("Play all".into()),
                    false,
                    false,
                    p,
                    move |this, _, cx| this.play_track_list(shelf_tracks.clone(), 0, cx),
                    cx,
                )
                .into_any_element(),
            )
        } else {
            None
        }
    };

    match shelf.layout {
        ShelfLayout::SpeedDial { rows_per_page } => {
            let content_w = if app.sidebar_collapsed {
                viewport_w - 224.0
            } else {
                viewport_w - 336.0
            }
            .max(544.0);
            let cols: usize = if content_w >= 960.0 { 6 } else { 4 };
            let rows = rows_per_page.max(1);
            let page_size = cols * rows;
            let gap_x = 16.0_f32;
            let gap_y = 12.0_f32;
            let tile_px = ((content_w - (cols - 1) as f32 * gap_x) / cols as f32)
                .floor()
                .clamp(124.0, 188.0);

            let total = shelf.items.len();
            let offset = app
                .shelf_offsets
                .get(&shelf_key)
                .copied()
                .unwrap_or(0)
                .min(total.saturating_sub(page_size));
            let key_prev = shelf_key.clone();
            let key_next = shelf_key.clone();
            let arrows = (total > page_size).then(|| {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(carousel_arrow_btn(
                        SharedString::from(format!("shelf_prev_{shelf_key}")),
                        MaterialIcon::ChevronLeft,
                        offset > 0,
                        p,
                        move |this, _, cx| {
                            this.page_shelf(
                                key_prev.clone(),
                                -(page_size as isize),
                                total,
                                page_size,
                                cx,
                            )
                        },
                        cx,
                    ))
                    .child(carousel_arrow_btn(
                        SharedString::from(format!("shelf_next_{shelf_key}")),
                        MaterialIcon::ChevronRight,
                        offset + page_size < total,
                        p,
                        move |this, _, cx| {
                            this.page_shelf(
                                key_next.clone(),
                                page_size as isize,
                                total,
                                page_size,
                                cx,
                            )
                        },
                        cx,
                    ))
                    .into_any_element()
            });
            let controls = match (header_action, arrows) {
                (Some(a), Some(ar)) => Some(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(a)
                        .child(ar)
                        .into_any_element(),
                ),
                (Some(a), None) => Some(a),
                (None, Some(ar)) => Some(ar),
                (None, None) => None,
            };

            let tiles: Vec<AnyElement> = shelf
                .items
                .iter()
                .enumerate()
                .skip(offset)
                .take(page_size)
                .filter_map(|(i, item)| {
                    render_speed_dial_tile(&shelf_key, i, item, tile_px, p, cx)
                })
                .collect();

            let mut grid = div().flex().flex_col().gap(px(gap_y));
            let mut tile_iter = tiles.into_iter();
            loop {
                let batch: Vec<AnyElement> = tile_iter.by_ref().take(cols).collect();
                if batch.is_empty() {
                    break;
                }
                grid = grid.child(div().flex().flex_row().gap(px(gap_x)).children(batch));
            }

            let grid_el: AnyElement = if app.shelf_offsets.contains_key(&shelf_key) {
                grid.with_animation(
                    SharedString::from(format!("speed_dial_{shelf_key}_{offset}")),
                    Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
                    |el, t| el.opacity(0.25 + 0.75 * t.clamp(0.0, 1.0)),
                )
                .into_any_element()
            } else {
                grid.into_any_element()
            };

            div()
                .flex()
                .flex_col()
                .gap_4()
                .child(shelf_header_with_avatar(
                    shelf.strapline.as_deref(),
                    shelf.strapline_thumbnail.as_deref(),
                    if title_str.is_empty() {
                        "Speed dial".to_owned()
                    } else {
                        title_str
                    },
                    controls,
                    p,
                ))
                .child(grid_el)
                .into_any_element()
        }
        ShelfLayout::NavigationGrid => {
            let has_icons = shelf.items.iter().any(|i| {
                matches!(
                    i,
                    BrowseItem::NavButton {
                        icon_type: Some(_),
                        ..
                    }
                )
            });
            let mut rows = div().flex().flex_col().gap_2p5();
            for (row_idx, chunk) in shelf.items.chunks(4).enumerate() {
                let mut row = div().flex().flex_row().gap_3();
                for (col_idx, item) in chunk.iter().enumerate() {
                    if let BrowseItem::NavButton {
                        label,
                        accent_rgb,
                        browse_id,
                        params,
                        icon_type,
                    } = item
                    {
                        let i = row_idx * 4 + col_idx;
                        let target_id = browse_id.clone();
                        let target_params = params.clone();
                        if has_icons {
                            let icon = map_nav_icon(icon_type.as_deref())
                                .unwrap_or(MaterialIcon::MusicNote);
                            row = row.child(
                                div()
                                    .id(SharedString::from(format!("{shelf_key}_nav_{i}")))
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(92.))
                                    .p_4()
                                    .rounded_lg()
                                    .bg(p.surface)
                                    .flex()
                                    .flex_col()
                                    .justify_between()
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(move |s| s.bg(p.surface_hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_browse_page(
                                            target_id.clone(),
                                            target_params.clone(),
                                            cx,
                                        );
                                    }))
                                    .child(material_icon(icon, 24.0, p.text_muted))
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(p.text)
                                            .truncate()
                                            .child(SharedString::from(label.clone())),
                                    ),
                            );
                        } else {
                            let stripe = rgb(*accent_rgb);
                            row = row.child(
                                div()
                                    .id(SharedString::from(format!("{shelf_key}_nav_{i}")))
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(48.))
                                    .rounded_md()
                                    .bg(p.surface)
                                    .overflow_hidden()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(move |s| s.bg(p.surface_hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_browse_page(
                                            target_id.clone(),
                                            target_params.clone(),
                                            cx,
                                        );
                                    }))
                                    .child(div().w(px(6.)).h_full().bg(stripe))
                                    .child(
                                        div()
                                            .px_3p5()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .truncate()
                                            .child(SharedString::from(label.clone())),
                                    ),
                            );
                        }
                    }
                }
                for _ in chunk.len()..4 {
                    row = row.child(div().flex_1().min_w_0());
                }
                rows = rows.child(row);
            }
            let mut wrap = div().flex().flex_col().gap_4();
            if !title_str.is_empty() {
                wrap = wrap.child(shelf_header_with_avatar(
                    shelf.strapline.as_deref(),
                    shelf.strapline_thumbnail.as_deref(),
                    title_str,
                    header_action,
                    p,
                ));
            }
            wrap.child(rows).into_any_element()
        }
        ShelfLayout::TrackColumns { rows_per_column } => {
            let rows_per_col = rows_per_column.max(1);
            let tracks: Vec<(&Track, &str)> = shelf
                .items
                .iter()
                .filter_map(|it| match it {
                    BrowseItem::Track {
                        track, subtitle, ..
                    } => Some((track, subtitle.as_str())),
                    _ => None,
                })
                .collect();
            let cols: Vec<&[(&Track, &str)]> = tracks.chunks(rows_per_col).collect();
            let visible_cols = 3usize;
            let total_cols = cols.len();
            let col_offset = app
                .shelf_offsets
                .get(&shelf_key)
                .copied()
                .unwrap_or(0)
                .min(total_cols.saturating_sub(visible_cols));
            let key_prev = shelf_key.clone();
            let key_next = shelf_key.clone();
            let arrows = (total_cols > visible_cols).then(|| {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(carousel_arrow_btn(
                        SharedString::from(format!("shelf_prev_{shelf_key}")),
                        MaterialIcon::ChevronLeft,
                        col_offset > 0,
                        p,
                        move |this, _, cx| {
                            this.page_shelf(
                                key_prev.clone(),
                                -(visible_cols as isize),
                                total_cols,
                                visible_cols,
                                cx,
                            )
                        },
                        cx,
                    ))
                    .child(carousel_arrow_btn(
                        SharedString::from(format!("shelf_next_{shelf_key}")),
                        MaterialIcon::ChevronRight,
                        col_offset + visible_cols < total_cols,
                        p,
                        move |this, _, cx| {
                            this.page_shelf(
                                key_next.clone(),
                                visible_cols as isize,
                                total_cols,
                                visible_cols,
                                cx,
                            )
                        },
                        cx,
                    ))
                    .into_any_element()
            });
            let controls = match (header_action, arrows) {
                (Some(a), Some(ar)) => Some(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(a)
                        .child(ar)
                        .into_any_element(),
                ),
                (Some(a), None) => Some(a),
                (None, Some(ar)) => Some(ar),
                (None, None) => None,
            };

            let mut grid = div().flex().flex_row().gap_5();
            let slice = &cols[col_offset..(col_offset + visible_cols).min(total_cols)];
            for (c_idx, col) in slice.iter().enumerate() {
                let mut col_div = div().flex_1().min_w_0().flex().flex_col().gap_1p5();
                for (r_idx, (track, subtitle)) in col.iter().enumerate() {
                    let idx = (col_offset + c_idx) * rows_per_col + r_idx;
                    col_div = col_div.child(render_compact_track_row_custom(
                        &shelf_key,
                        idx,
                        track,
                        Some(subtitle),
                        current_id == Some(track.video_id.as_str()),
                        app.downloading_ids.contains(&track.video_id),
                        false,
                        p,
                        cx,
                    ));
                }
                grid = grid.child(col_div);
            }
            for _ in slice.len()..visible_cols {
                grid = grid.child(div().flex_1().min_w_0());
            }

            div()
                .flex()
                .flex_col()
                .gap_4()
                .child(shelf_header_with_avatar(
                    shelf.strapline.as_deref(),
                    shelf.strapline_thumbnail.as_deref(),
                    title_str,
                    controls,
                    p,
                ))
                .child(grid)
                .into_any_element()
        }
        ShelfLayout::List => {
            let mut list = div().flex().flex_col().gap_1();
            for (idx, item) in shelf.items.iter().enumerate() {
                match item {
                    BrowseItem::Track {
                        track, subtitle, ..
                    } => {
                        list = list.child(render_compact_track_row_custom(
                            &shelf_key,
                            idx,
                            track,
                            Some(subtitle.as_str()),
                            current_id == Some(track.video_id.as_str()),
                            app.downloading_ids.contains(&track.video_id),
                            track.duration.is_some(),
                            p,
                            cx,
                        ));
                    }
                    other => {
                        if let Some(card) = render_browse_item_card(&shelf_key, idx, other, p, cx) {
                            list = list.child(card);
                        }
                    }
                }
            }
            let mut wrap = div().flex().flex_col().gap_4();
            if !title_str.is_empty() {
                wrap = wrap.child(shelf_header(
                    shelf.strapline.as_deref(),
                    title_str,
                    header_action,
                    p,
                ));
            }
            wrap.child(list).into_any_element()
        }
        ShelfLayout::CardGrid => {
            let cols = if app.sidebar_collapsed { 6 } else { 5 };
            let cards: Vec<AnyElement> = shelf
                .items
                .iter()
                .enumerate()
                .filter_map(|(idx, item)| render_browse_item_card(&shelf_key, idx, item, p, cx))
                .collect();
            let mut rows = div().flex().flex_col().gap_4();
            let mut iter = cards.into_iter();
            loop {
                let batch: Vec<AnyElement> = iter.by_ref().take(cols).collect();
                if batch.is_empty() {
                    break;
                }
                rows = rows.child(div().flex().flex_row().gap_3().children(batch));
            }
            let mut wrap = div().flex().flex_col().gap_4();
            if !title_str.is_empty() {
                wrap = wrap.child(shelf_header(
                    shelf.strapline.as_deref(),
                    title_str,
                    header_action,
                    p,
                ));
            }
            wrap.child(rows).into_any_element()
        }
        ShelfLayout::Carousel => {
            let cards: Vec<AnyElement> = shelf
                .items
                .iter()
                .enumerate()
                .filter_map(|(idx, item)| render_browse_item_card(&shelf_key, idx, item, p, cx))
                .collect();
            render_carousel_shelf_full(
                app,
                &shelf_key,
                shelf.strapline.as_deref(),
                shelf.strapline_thumbnail.as_deref(),
                title_str,
                header_action,
                cards,
                p,
                cx,
            )
            .into_any_element()
        }
    }
}

fn render_browse_chips(
    prefix: &str,
    chips: &[pm_core::HomeChip],
    is_home: bool,
    browse_id: &str,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> Div {
    let mut chips_row = div().flex().flex_row().flex_wrap().gap_2p5();
    for (i, chip) in chips.iter().enumerate() {
        let params = chip.params.clone();
        let target_browse_id = browse_id.to_owned();
        chips_row = chips_row.child(chip_pill(
            SharedString::from(format!("{prefix}_chip_{i}")),
            chip.label.clone(),
            chip.is_selected,
            p,
            move |this, _, cx| {
                if is_home {
                    this.select_home_chip(params.clone(), cx);
                } else {
                    this.open_browse_page(target_browse_id.clone(), params.clone(), cx);
                }
            },
            cx,
        ));
    }
    chips_row
}

fn render_home_page(
    app: &PineappleApp,
    viewport_w: f32,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let p = app.palette;
    let current_id = app.queue.current_track().map(|t| t.video_id.clone());

    let chips_row = if app.home_chips.is_empty() {
        let mut fallback = div().flex().flex_row().flex_wrap().gap_2p5();
        for (i, &topic) in QUICK_SEARCH_TOPICS.iter().enumerate() {
            fallback = fallback.child(chip_pill(
                SharedString::from(format!("quick_topic_{i}")),
                topic,
                false,
                p,
                move |this, _, cx| {
                    this.search_input
                        .update(cx, |input, cx| input.set_text(topic, cx));
                    this.submit_search(topic.to_owned(), cx);
                },
                cx,
            ));
        }
        fallback
    } else {
        render_browse_chips("home", &app.home_chips, true, "FEmusic_home", p, cx)
    };

    let mut root = div().flex().flex_col().gap_8().child(chips_row);

    let Some(page) = &app.home_page else {
        return root.child(
            div()
                .text_sm()
                .text_color(p.text_muted)
                .child("Loading YouTube Music Home feed..."),
        );
    };

    if app.is_loading_feed && page.shelves.is_empty() {
        return root.child(
            div()
                .text_sm()
                .text_color(p.text_muted)
                .child("Loading YouTube Music Home feed..."),
        );
    }

    if page.shelves.is_empty() {
        return root.child(
            div()
                .p_6()
                .rounded_lg()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .text_sm()
                .text_color(p.text_muted)
                .child("No shelves returned by YouTube Music."),
        );
    }

    for (sec_idx, shelf) in page.shelves.iter().enumerate() {
        root = root.child(render_browse_shelf(
            app,
            "home",
            sec_idx,
            shelf,
            current_id.as_deref(),
            viewport_w,
            p,
            cx,
        ));
    }

    if page.continuation.is_some() {
        let label = if app.is_loading_more_home {
            "Loading more..."
        } else {
            "Load more"
        };
        root = root.child(
            div().flex().justify_center().pt_2().child(pill_btn(
                "home_load_more",
                None,
                Some(label.into()),
                false,
                false,
                p,
                |this, _, cx| {
                    this.load_more_home();
                    cx.notify();
                },
                cx,
            )),
        );
    }

    root
}

fn render_explore_page(
    app: &PineappleApp,
    viewport_w: f32,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let p = app.palette;
    let current_id = app.queue.current_track().map(|t| t.video_id.clone());

    let Some(page) = &app.explore_page else {
        return div()
            .text_sm()
            .text_color(p.text_muted)
            .child("Loading YouTube Music Explore...");
    };

    let mut root = div().flex().flex_col().gap_8();
    if !page.chips.is_empty() {
        root = root.child(render_browse_chips(
            "explore",
            &page.chips,
            false,
            &page.browse_id,
            p,
            cx,
        ));
    }
    for (sec_idx, shelf) in page.shelves.iter().enumerate() {
        root = root.child(render_browse_shelf(
            app,
            "explore",
            sec_idx,
            shelf,
            current_id.as_deref(),
            viewport_w,
            p,
            cx,
        ));
    }
    root
}

fn render_browse_detail_page(
    app: &PineappleApp,
    page: &BrowsePage,
    viewport_w: f32,
    cx: &mut Context<PineappleApp>,
) -> Div {
    let p = app.palette;
    let current_id = app.queue.current_track().map(|t| t.video_id.clone());
    let mut root = div()
        .flex()
        .flex_col()
        .gap_8()
        .child(
            div().flex().flex_row().items_center().gap_3().child(pill_btn(
                "detail_back",
                Some(MaterialIcon::Back),
                Some("Back".into()),
                false,
                false,
                p,
                |this, _, cx| this.close_detail(cx),
                cx,
            )),
        );
    if let Some(title) = &page.title {
        root = root.child(section_heading(title.clone(), p));
    }
    if !page.chips.is_empty() {
        root = root.child(render_browse_chips(
            "detail_browse",
            &page.chips,
            false,
            &page.browse_id,
            p,
            cx,
        ));
    }
    for (sec_idx, shelf) in page.shelves.iter().enumerate() {
        root = root.child(render_browse_shelf(
            app,
            "detail_browse",
            sec_idx,
            shelf,
            current_id.as_deref(),
            viewport_w,
            p,
            cx,
        ));
    }
    if page.continuation.is_some() {
        let label = if app.is_loading_more_detail {
            "Loading more..."
        } else {
            "Load more"
        };
        root = root.child(
            div().flex().justify_center().pt_2().child(pill_btn(
                "detail_load_more",
                None,
                Some(label.into()),
                false,
                false,
                p,
                |this, _, cx| this.load_more_detail_browse(cx),
                cx,
            )),
        );
    }
    root
}

fn render_search_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let current_id = app.queue.current_track().map(|t| t.video_id.clone());

    if app.is_searching {
        return div()
            .text_sm()
            .text_color(p.text_muted)
            .child("Searching YouTube Music...");
    }

    let Some(res) = &app.search_results else {
        return div()
            .text_sm()
            .text_color(p.text_muted)
            .child("Type in the search bar above and press Enter (Ctrl+F).");
    };

    let mut root = div()
        .flex()
        .flex_col()
        .gap_8()
        .child(shelf_header(
            Some("Search results"),
            res.query.clone(),
            None,
            p,
        ));

    if !res.songs.is_empty() {
        let play_songs = res.songs.clone();
        let play_all = pill_btn(
            "search_play_all",
            None,
            Some("Play all".into()),
            false,
            false,
            p,
            move |this, _, cx| this.play_track_list(play_songs.clone(), 0, cx),
            cx,
        )
        .into_any_element();

        let mut list = div().flex().flex_col().gap_1();
        for (i, track) in res.songs.iter().enumerate() {
            list = list.child(render_compact_track_row(
                "search",
                i,
                track,
                current_id.as_deref() == Some(track.video_id.as_str()),
                app.downloading_ids.contains(&track.video_id),
                true,
                p,
                cx,
            ));
        }

        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(shelf_header(None, "Songs", Some(play_all), p))
                .child(list),
        );
    }

    if !res.videos.is_empty() {
        let play_videos = res.videos.clone();
        let play_all = pill_btn(
            "search_vid_play_all",
            None,
            Some("Play all".into()),
            false,
            false,
            p,
            move |this, _, cx| this.play_track_list(play_videos.clone(), 0, cx),
            cx,
        )
        .into_any_element();

        let mut list = div().flex().flex_col().gap_1();
        for (i, track) in res.videos.iter().enumerate() {
            list = list.child(render_compact_track_row(
                "search_vid",
                i,
                track,
                current_id.as_deref() == Some(track.video_id.as_str()),
                app.downloading_ids.contains(&track.video_id),
                true,
                p,
                cx,
            ));
        }

        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(shelf_header(None, "Videos", Some(play_all), p))
                .child(list),
        );
    }

    if !res.albums.is_empty() {
        let cards: Vec<AnyElement> = res
            .albums
            .iter()
            .enumerate()
            .map(|(i, alb)| render_album_shelf_card("search", i, alb, p, cx))
            .collect();
        root = root.child(render_carousel_shelf(
            app,
            "search_albums",
            None,
            "Albums",
            cards,
            p,
            cx,
        ));
    }

    if !res.artists.is_empty() {
        let cards: Vec<AnyElement> = res
            .artists
            .iter()
            .enumerate()
            .map(|(i, artist)| render_artist_shelf_card(i, artist, p, cx))
            .collect();
        root = root.child(render_carousel_shelf(
            app,
            "search_artists",
            None,
            "Artists",
            cards,
            p,
            cx,
        ));
    }

    if !res.playlists.is_empty() {
        let cards: Vec<AnyElement> = res
            .playlists
            .iter()
            .enumerate()
            .map(|(i, pl)| render_playlist_shelf_card("search", i, pl, p, cx))
            .collect();
        root = root.child(render_carousel_shelf(
            app,
            "search_playlists",
            None,
            "Community playlists",
            cards,
            p,
            cx,
        ));
    }

    root
}

fn render_detail_page(
    app: &PineappleApp,
    detail: &DetailPage,
    viewport_w: f32,
    cx: &mut Context<PineappleApp>,
) -> AnyElement {
    let p = app.palette;
    let current_id = app.queue.current_track().map(|t| t.video_id.clone());

    let (kind_label, title, subtitle, thumb, tracks) = match detail {
        DetailPage::Browse(page) => {
            return render_browse_detail_page(app, page, viewport_w, cx).into_any_element();
        }
        DetailPage::Album(a) => (
            "Album",
            a.summary.title.clone(),
            a.summary.artist.clone().unwrap_or_else(|| "Album".to_owned()),
            a.summary.thumbnails.first().map(|t| t.url.as_str()),
            a.tracks.clone(),
        ),
        DetailPage::Artist(a) => (
            "Artist",
            a.summary.name.clone(),
            a.summary
                .subscribers
                .clone()
                .unwrap_or_else(|| "Artist".to_owned()),
            a.summary.thumbnails.first().map(|t| t.url.as_str()),
            a.top_songs.clone(),
        ),
        DetailPage::Playlist(pl) => (
            "Playlist",
            pl.summary.title.clone(),
            pl.summary
                .author
                .clone()
                .unwrap_or_else(|| "Playlist".to_owned()),
            pl.summary.thumbnails.first().map(|t| t.url.as_str()),
            pl.tracks.clone(),
        ),
    };

    let play_all_tracks = tracks.clone();
    let mut track_list = div().flex().flex_col().gap_1();
    for (i, track) in tracks.iter().enumerate() {
        track_list = track_list.child(render_compact_track_row(
            "detail",
            i,
            track,
            current_id.as_deref() == Some(track.video_id.as_str()),
            app.downloading_ids.contains(&track.video_id),
            true,
            p,
            cx,
        ));
    }

    div()
        .flex()
        .flex_col()
        .gap_6()
        .child(
            div().flex().flex_row().items_center().child(pill_btn(
                "detail_back",
                Some(MaterialIcon::Back),
                Some("Back".into()),
                false,
                false,
                p,
                |this, _, cx| {
                    this.close_detail(cx);
                },
                cx,
            )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_6()
                .child(artwork(
                    thumb,
                    160.0,
                    if matches!(detail, DetailPage::Artist(_)) {
                        80.0
                    } else {
                        8.0
                    },
                    p,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(p.text_muted)
                                .child(kind_label),
                        )
                        .child(
                            div()
                                .text_2xl()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(p.text)
                                .child(title),
                        )
                        .child(div().text_sm().text_color(p.text_muted).child(subtitle))
                        .child(
                            div()
                                .mt_1()
                                .flex()
                                .flex_row()
                                .gap_2()
                                .child(pill_btn(
                                    "detail_play_all",
                                    Some(MaterialIcon::Play),
                                    Some("Play all".into()),
                                    true,
                                    false,
                                    p,
                                    move |this, _, cx| {
                                        this.play_track_list(play_all_tracks.clone(), 0, cx);
                                    },
                                    cx,
                                )),
                        ),
                ),
        )
        .child(track_list)
        .into_any_element()
}

fn render_queue_items_list(app: &PineappleApp, p: ThemePalette, cx: &mut Context<PineappleApp>) -> Div {
    let tracks = app.queue.tracks();
    let cur = app.queue.current_index();
    let mut list = div().flex().flex_col().gap_1();

    for (i, track) in tracks.iter().enumerate() {
        let is_active = cur == Some(i);
        list = list.child(
            div()
                .id(SharedString::from(format!("q_item_{i}")))
                .px_2p5()
                .py_1p5()
                .rounded_md()
                .bg(if is_active { p.surface_active } else { p.bg })
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .hover(move |s| if is_active { s } else { s.bg(p.surface_hover) })
                .child(
                    div()
                        .id(SharedString::from(format!("q_jump_{i}")))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .cursor(CursorStyle::PointingHand)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.jump_queue(i, cx);
                        }))
                        .child(artwork(
                            track.best_thumbnail().map(|t| t.url.as_str()),
                            40.0,
                            4.0,
                            p,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(if is_active { p.accent } else { p.text })
                                        .truncate()
                                        .child(SharedString::from(track.title.clone())),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_muted)
                                        .truncate()
                                        .child(SharedString::from(track.artists_display())),
                                ),
                        ),
                )
                .child(ghost_icon_btn(
                    SharedString::from(format!("q_rem_{i}")),
                    MaterialIcon::Delete,
                    18.0,
                    30.0,
                    false,
                    p,
                    move |this, _, cx| {
                        this.queue.remove(i);
                        cx.notify();
                    },
                    cx,
                )),
        );
    }

    list
}

fn render_lyrics_lines_body(
    app: &PineappleApp,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> Div {
    let Some((_, lyrics)) = &app.lyrics else {
        return div().py_4().text_sm().text_color(p.text_muted).child(
            "Play a track with the Synced Lyrics plugin enabled to view time-synced or plain lyrics.",
        );
    };

    let active_idx = lyrics.active_line_at(app.snapshot.position);
    let mut body = div().flex().flex_col().gap_1p5();

    if lyrics.is_synced && !lyrics.lines.is_empty() {
        for (i, line) in lyrics.lines.iter().enumerate() {
            let is_active = active_idx == Some(i);
            let start = line.start;
            let text = if line.text.is_empty() {
                "♪".to_owned()
            } else {
                line.text.clone()
            };
            body = body.child(
                div()
                    .id(SharedString::from(format!("lyric_line_{i}")))
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .bg(if is_active { p.surface_active } else { p.bg })
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| s.bg(p.surface))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.seek_to(start, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_base()
                            .font_weight(if is_active {
                                gpui::FontWeight::BOLD
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(if is_active { p.text } else { p.text_muted })
                            .child(SharedString::from(text)),
                    ),
            );
        }
        return body;
    }

    if let Some(plain) = &lyrics.plain {
        return body.child(
            div()
                .p_4()
                .rounded_lg()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .text_sm()
                .text_color(p.text)
                .child(SharedString::from(plain.clone())),
        );
    }

    body
}

fn render_now_playing_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let track = app.snapshot.track.as_ref();
    let title = track
        .map(|t| t.title.clone())
        .unwrap_or_else(|| "Nothing playing".to_owned());
    let subtitle = match track {
        Some(t) => match &t.album {
            Some(alb) => format!("{} • {}", t.artists_display(), alb.title),
            None => t.artists_display(),
        },
        None => "Select any track to start playing".to_owned(),
    };
    let thumb = track.and_then(|t| t.best_thumbnail().map(|th| th.url.as_str()));
    let is_up_next = app.watch_tab == WatchTab::UpNext;
    let right_body = if is_up_next {
        if app.queue.tracks().is_empty() {
            div()
                .py_4()
                .text_sm()
                .text_color(p.text_muted)
                .child("Queue is empty.")
        } else {
            render_queue_items_list(app, p, cx)
        }
    } else {
        render_lyrics_lines_body(app, p, cx)
    };

    let content = div()
        .flex_1()
        .min_h_0()
        .px_8()
        .pt(px(80.))
        .pb_6()
        .flex()
        .flex_row()
        .gap_8()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_5()
                .child(artwork(thumb, 320.0, 10.0, p))
                .child(
                    div()
                        .max_w(px(420.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .text_xl()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(p.text)
                                .truncate()
                                .child(SharedString::from(title)),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(p.text_muted)
                                .truncate()
                                .child(SharedString::from(subtitle)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .justify_center()
                        .gap_2()
                        .child(pill_btn(
                            "watch_radio",
                            Some(MaterialIcon::Radio),
                            Some("Play radio".into()),
                            false,
                            false,
                            p,
                            |this, _, cx| this.fill_radio_from_current(cx),
                            cx,
                        ))
                        .child(pill_btn(
                            "watch_dl",
                            Some(MaterialIcon::Download),
                            Some("Download".into()),
                            false,
                            false,
                            p,
                            |this, _, cx| this.download_current_track(cx),
                            cx,
                        ))
                        .child(pill_btn(
                            "watch_eq",
                            Some(MaterialIcon::Equalizer),
                            Some("Equalizer".into()),
                            false,
                            false,
                            p,
                            |this, _, cx| this.select_nav_tab(NavTab::Equalizer, cx),
                            cx,
                        ))
                        .child(pill_btn(
                            "watch_close",
                            Some(MaterialIcon::ArrowDropDown),
                            Some("Minimize".into()),
                            false,
                            false,
                            p,
                            |this, _, cx| this.toggle_now_playing(cx),
                            cx,
                        )),
                ),
        )
        .child(
            div()
                .w(px(440.))
                .flex_shrink_0()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .border_b_1()
                        .border_color(p.border)
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_6()
                                .child(
                                    div()
                                        .id("watch_tab_upnext")
                                        .pb_2p5()
                                        .border_b_2()
                                        .border_color(if is_up_next { p.text } else { p.bg })
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(if is_up_next { p.text } else { p.text_muted })
                                        .cursor(CursorStyle::PointingHand)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_watch_tab(WatchTab::UpNext, cx);
                                        }))
                                        .child("UP NEXT"),
                                )
                                .child(
                                    div()
                                        .id("watch_tab_lyrics")
                                        .pb_2p5()
                                        .border_b_2()
                                        .border_color(if !is_up_next { p.text } else { p.bg })
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(if !is_up_next { p.text } else { p.text_muted })
                                        .cursor(CursorStyle::PointingHand)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_watch_tab(WatchTab::Lyrics, cx);
                                        }))
                                        .child("LYRICS"),
                                ),
                        )
                        .when(is_up_next, |el| {
                            el.child(
                                div()
                                    .pb_1p5()
                                    .flex()
                                    .flex_row()
                                    .gap_1()
                                    .child(ghost_icon_btn(
                                        "watch_clear_q",
                                        MaterialIcon::Delete,
                                        17.0,
                                        28.0,
                                        false,
                                        p,
                                        |this, _, cx| this.clear_queue(cx),
                                        cx,
                                    )),
                            )
                        }),
                )
                .child(
                    div()
                        .id("watch_right_scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&app.watch_scroll.handle)
                        .on_scroll(cx.listener(|this, ev, window, cx| {
                            this.on_pane_scroll(ScrollPane::Watch, ev, window, cx);
                        }))
                        .child(smooth_reveal(
                            right_body,
                            ("watch_tab_body", app.watch_transition_gen),
                            150,
                            6.0,
                        )),
                ),
        );

    div()
        .flex_1()
        .min_h_0()
        .bg(p.bg)
        .flex()
        .flex_col()
        .child(smooth_reveal(
            content,
            ("now_playing_body", app.view_transition_gen),
            180,
            10.0,
        ))
}

fn render_queue_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let tracks = app.queue.tracks();

    let controls = div()
        .flex()
        .flex_row()
        .gap_2()
        .child(pill_btn(
            "queue_fill_radio",
            Some(MaterialIcon::Radio),
            Some("Fill radio".into()),
            false,
            false,
            p,
            |this, _, cx| this.fill_radio_from_current(cx),
            cx,
        ))
        .child(pill_btn(
            "queue_clear",
            Some(MaterialIcon::Delete),
            Some("Clear".into()),
            false,
            false,
            p,
            |this, _, cx| this.clear_queue(cx),
            cx,
        ))
        .into_any_element();

    let mut root = div().flex().flex_col().gap_4().child(shelf_header(
        None,
        format!("Playback Queue ({})", tracks.len()),
        Some(controls),
        p,
    ));

    if tracks.is_empty() {
        return root.child(
            div()
                .text_sm()
                .text_color(p.text_muted)
                .child("Queue is empty. Play or enqueue any track from Home, Explore, or Search."),
        );
    }

    root = root.child(render_queue_items_list(app, p, cx));
    root
}

fn render_lyrics_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let source = app
        .lyrics
        .as_ref()
        .map(|(_, l)| format!("Source: {}", l.source));

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(shelf_header(
            source.as_deref(),
            "Lyrics",
            None,
            p,
        ))
        .child(render_lyrics_lines_body(app, p, cx))
}

fn render_library_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let is_authed = app.ytm.as_ref().is_some_and(|y| y.is_authenticated());

    let actions = div()
        .flex()
        .flex_row()
        .gap_2()
        .child(pill_btn(
            "lib_open_queue",
            Some(MaterialIcon::Queue),
            Some("Playback Queue".into()),
            false,
            false,
            p,
            |this, _, cx| this.select_nav_tab(NavTab::Queue, cx),
            cx,
        ))
        .child(pill_btn(
            "lib_open_downloads",
            Some(MaterialIcon::Download),
            Some("Offline Downloads".into()),
            false,
            false,
            p,
            |this, _, cx| this.select_nav_tab(NavTab::Downloads, cx),
            cx,
        ))
        .into_any_element();

    let account_banner = div()
        .p_5()
        .rounded_xl()
        .bg(p.surface)
        .border_1()
        .border_color(p.border)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(if is_authed {
                            "YouTube Music account connected"
                        } else {
                            "Sign in to sync your YouTube Music library"
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_muted)
                        .child(if is_authed {
                            "Signed in via Google session cookies. Manage account, plugins, and audio settings in Account & Settings."
                        } else {
                            "Sign in with Google directly via the built-in WebView2 window to sync liked tracks and playlists."
                        }),
                ),
        )
        .child(pill_btn(
            "lib_signin_btn",
            Some(MaterialIcon::Person),
            Some(SharedString::from(if is_authed {
                "Account"
            } else {
                "Sign in"
            })),
            !is_authed,
            false,
            p,
            |this, _, cx| {
                if this.ytm.as_ref().is_some_and(|c| c.is_authenticated()) {
                    this.select_nav_tab(NavTab::Plugins, cx);
                } else {
                    this.open_web_sign_in(cx);
                }
            },
            cx,
        ));

    div()
        .flex()
        .flex_col()
        .gap_6()
        .child(shelf_header(None, "Library", Some(actions), p))
        .child(account_banner)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(shelf_header(
                    None,
                    format!("Offline Downloads ({})", app.downloads.len()),
                    None,
                    p,
                ))
                .child(render_downloads_items(app, "lib_dl", p, cx)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(shelf_header(
                    None,
                    format!("Queue ({})", app.queue.tracks().len()),
                    None,
                    p,
                ))
                .child(render_queue_items_list(app, p, cx)),
        )
}

fn render_downloads_items(
    app: &PineappleApp,
    id_prefix: &str,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> Div {
    let mut list = div().flex().flex_col().gap_2();
    if app.downloads.is_empty() {
        return list.child(
            div()
                .text_sm()
                .text_color(p.text_muted)
                .child("No offline tracks yet. Click the download icon on any song row to save it locally."),
        );
    }

    for (i, path) in app.downloads.iter().enumerate() {
        let play_path = path.clone();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("track")
            .to_owned();
        list = list.child(
            div()
                .id(SharedString::from(format!("{id_prefix}_item_{i}")))
                .px_3()
                .py_2()
                .rounded_md()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(div().text_sm().truncate().child(SharedString::from(name)))
                .child(pill_btn(
                    SharedString::from(format!("{id_prefix}_play_{i}")),
                    Some(MaterialIcon::Play),
                    Some("Play".into()),
                    true,
                    false,
                    p,
                    move |this, _, cx| this.play_local_file(play_path.clone(), cx),
                    cx,
                )),
        );
    }
    list
}

fn render_downloads_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let folder = app.config.resolved_downloads_dir();
    let rescan = pill_btn(
        "dl_refresh",
        Some(MaterialIcon::Refresh),
        Some("Rescan folder".into()),
        false,
        false,
        p,
        |this, _, cx| {
            this.downloads =
                pm_plugins::list_downloaded_files(&this.config.resolved_downloads_dir());
            cx.notify();
        },
        cx,
    )
    .into_any_element();

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(shelf_header(
            Some(&format!("Folder: {}", folder.display())),
            format!("Offline Downloads ({})", app.downloads.len()),
            Some(rescan),
            p,
        ))
        .child(render_downloads_items(app, "dl", p, cx))
}

fn render_equalizer_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let audio_cfg = &app.config.audio;

    let mut presets_row = div().flex().flex_row().flex_wrap().gap_2();
    for (idx, preset) in EQ_PRESETS.iter().enumerate() {
        let is_active = audio_cfg
            .eq_gains_db
            .iter()
            .zip(preset.gains_db.iter())
            .all(|(a, b)| (a - b).abs() < 0.01);
        presets_row = presets_row.child(chip_pill(
            SharedString::from(format!("eq_preset_{idx}")),
            preset.name,
            is_active,
            p,
            move |this, _, cx| this.apply_eq_preset(idx, cx),
            cx,
        ));
    }

    let mut bands_box = div()
        .p_4()
        .rounded_lg()
        .bg(p.surface)
        .border_1()
        .border_color(p.border)
        .flex()
        .flex_col()
        .gap_2p5();
    for (band, &hz) in EQ_BAND_FREQUENCIES_HZ.iter().enumerate() {
        let gain = audio_cfg.eq_gains_db[band];
        let norm = ((gain + 12.0) / 24.0).clamp(0.0, 1.0);
        let freq_label = if hz >= 1000.0 {
            format!("{:.0} kHz", hz / 1000.0)
        } else {
            format!("{hz:.0} Hz")
        };
        let app_entity = cx.entity();
        bands_box = bands_box.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(64.))
                        .text_xs()
                        .text_color(p.text_muted)
                        .child(SharedString::from(freq_label)),
                )
                .child(div().flex_1().child(horizontal_slider(
                    SharedString::from(format!("eq_band_{band}")),
                    app.eq_sliders[band].clone(),
                    norm,
                    p,
                    move |ratio, _, cx| {
                        let db = (ratio * 24.0) - 12.0;
                        app_entity.update(cx, |this, cx| {
                            this.set_eq_band(band, db, cx);
                        });
                    },
                )))
                .child(
                    div()
                        .w(px(58.))
                        .text_xs()
                        .text_right()
                        .child(SharedString::from(format!("{gain:+.1} dB"))),
                ),
        );
    }

    let mut dsp_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap_2()
        .child(pill_btn(
            "dsp_compressor",
            Some(if audio_cfg.compressor_enabled {
                MaterialIcon::Check
            } else {
                MaterialIcon::Tune
            }),
            Some(SharedString::from(if audio_cfg.compressor_enabled {
                "Compressor: ON"
            } else {
                "Compressor: OFF"
            })),
            false,
            audio_cfg.compressor_enabled,
            p,
            |this, _, cx| this.toggle_compressor(cx),
            cx,
        ))
        .child(pill_btn(
            "dsp_skip_silences",
            Some(if audio_cfg.skip_silences {
                MaterialIcon::Check
            } else {
                MaterialIcon::Tune
            }),
            Some(SharedString::from(if audio_cfg.skip_silences {
                "Skip Silences: ON"
            } else {
                "Skip Silences: OFF"
            })),
            false,
            audio_cfg.skip_silences,
            p,
            |this, _, cx| this.toggle_skip_silences(cx),
            cx,
        ));
    for ms in [0_u32, 1500, 3000, 5000] {
        let label = if ms == 0 {
            "Crossfade: Off".to_owned()
        } else {
            format!("Fade: {:.1}s", ms as f32 / 1000.0)
        };
        dsp_row = dsp_row.child(pill_btn(
            SharedString::from(format!("dsp_xfade_{ms}")),
            None,
            Some(SharedString::from(label)),
            false,
            audio_cfg.crossfade_ms == ms,
            p,
            move |this, _, cx| this.set_crossfade_ms(ms, cx),
            cx,
        ));
    }

    let eq_master = pill_btn(
        "eq_master_toggle",
        Some(MaterialIcon::Tune),
        Some(SharedString::from(if audio_cfg.eq_enabled {
            "EQ: ON"
        } else {
            "EQ: OFF"
        })),
        false,
        audio_cfg.eq_enabled,
        p,
        |this, _, cx| this.toggle_eq_enabled(cx),
        cx,
    )
    .into_any_element();

    div()
        .flex()
        .flex_col()
        .gap_6()
        .child(shelf_header(None, "Equalizer & Audio DSP", Some(eq_master), p))
        .child(presets_row)
        .child(bands_box)
        .child(
            div()
                .p_4()
                .rounded_lg()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .flex()
                .flex_col()
                .gap_3()
                .child(div().text_base().font_weight(gpui::FontWeight::BOLD).child("Audio Enhancements"))
                .child(dsp_row),
        )
        .child(
            div()
                .p_4()
                .rounded_lg()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .flex()
                .flex_col()
                .gap_3()
                .child(div().text_base().font_weight(gpui::FontWeight::BOLD).child("Live Spectrum Visualizer"))
                .child(app.spectrum_view.clone()),
        )
}

fn render_plugins_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;

    let mut plugins_box = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(shelf_header(None, "Plugins & Extensions", None, p));

    for (meta, enabled) in &app.plugins_state {
        let id = meta.id;
        let is_enabled = *enabled;
        plugins_box = plugins_box.child(
            div()
                .p_4()
                .rounded_lg()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(meta.name),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(p.surface_active)
                                        .text_xs()
                                        .text_color(p.text_muted)
                                        .child(meta.category.label()),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .child(meta.description),
                        ),
                )
                .child(pill_btn(
                    SharedString::from(format!("plugin_toggle_{id}")),
                    Some(if is_enabled {
                        MaterialIcon::Check
                    } else {
                        MaterialIcon::Plugins
                    }),
                    Some(SharedString::from(if is_enabled {
                        "Enabled"
                    } else {
                        "Disabled"
                    })),
                    false,
                    is_enabled,
                    p,
                    move |this, _, cx| this.toggle_plugin(id, cx),
                    cx,
                )),
        );
    }

    let mut themes_row = div().flex().flex_row().flex_wrap().gap_2();
    for (i, &preset) in THEME_PRESETS.iter().enumerate() {
        themes_row = themes_row.child(pill_btn(
            SharedString::from(format!("theme_preset_{i}")),
            Some(MaterialIcon::Palette),
            Some(SharedString::from(preset)),
            false,
            app.config.theme.preset == preset,
            p,
            move |this, _, cx| this.set_theme_preset(preset, cx),
            cx,
        ));
    }

    div()
        .flex()
        .flex_col()
        .gap_6()
        .child(plugins_box)
        .child(
            div()
                .p_4()
                .rounded_lg()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .flex()
                .flex_col()
                .gap_3()
                .child(div().text_base().font_weight(gpui::FontWeight::BOLD).child("Theme Presets"))
                .child(themes_row),
        )
        .child(
            div()
                .p_4()
                .rounded_lg()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .text_base()
                        .font_weight(gpui::FontWeight::BOLD)
                        .child("YouTube Music Account"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .child(if app.ytm.as_ref().is_some_and(|c| c.is_authenticated()) {
                                    "Connected to YouTube Music with persisted session cookies (WebView2 worker keeps the session warm)."
                                } else {
                                    "Use the built-in Google sign-in window (recommended) or fall back to manual Cookie / OAuth device code."
                                }),
                        )
                        .child(pill_btn(
                            "auth_webview_action",
                            Some(MaterialIcon::Person),
                            Some(SharedString::from(
                                if app.ytm.as_ref().is_some_and(|c| c.is_authenticated()) {
                                    "Sign out"
                                } else {
                                    "Sign in with Google"
                                },
                            )),
                            !app.ytm.as_ref().is_some_and(|c| c.is_authenticated()),
                            false,
                            p,
                            |this, _, cx| {
                                if this.ytm.as_ref().is_some_and(|c| c.is_authenticated()) {
                                    this.web_sign_out(cx);
                                } else {
                                    this.open_web_sign_in(cx);
                                }
                            },
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().child(app.cookie_input.clone()))
                        .child(pill_btn(
                            "auth_cookie_apply",
                            Some(MaterialIcon::Key),
                            Some("Use Cookie".into()),
                            false,
                            false,
                            p,
                            |this, _, cx| this.apply_cookie_auth(cx),
                            cx,
                        ))
                        .child(pill_btn(
                            "auth_oauth_start",
                            Some(MaterialIcon::Key),
                            Some("OAuth Device Code".into()),
                            true,
                            false,
                            p,
                            |this, _, cx| this.start_oauth_login(cx),
                            cx,
                        )),
                )
                .when_some(app.oauth_pending.as_ref(), |el, (_, code)| {
                    el.child(
                        div()
                            .p_3()
                            .rounded_md()
                            .bg(p.accent_soft)
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(div().text_xs().child(SharedString::from(format!(
                                "Visit {} and enter code: {}",
                                code.verification_url, code.user_code
                            ))))
                            .child(pill_btn(
                                "auth_oauth_poll",
                                Some(MaterialIcon::Check),
                                Some("Complete Sign-In".into()),
                                false,
                                true,
                                p,
                                |this, _, cx| this.complete_oauth_login(cx),
                                cx,
                            )),
                    )
                }),
        )
        .child(
            div()
                .p_4()
                .rounded_lg()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .text_base()
                        .font_weight(gpui::FontWeight::BOLD)
                        .child("ListenBrainz Scrobbler Token"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().child(app.scrobble_token_input.clone()))
                        .child(pill_btn(
                            "scrobbler_save",
                            Some(MaterialIcon::Save),
                            Some("Save Token".into()),
                            false,
                            false,
                            p,
                            |this, _, cx| this.save_scrobbler_token(cx),
                            cx,
                        )),
                ),
        )
}

pub fn render_mini_player(
    app: &PineappleApp,
    _window: &mut Window,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let p = app.palette;
    let track = app.snapshot.track.as_ref();
    let title = track
        .map(|t| t.title.clone())
        .unwrap_or_else(|| "Pineapple Music".to_owned());
    let artist = track
        .map(|t| t.artists_display())
        .unwrap_or_else(|| "Mini Player".to_owned());
    let thumb = track.and_then(|t| t.best_thumbnail().map(|th| th.url.as_str()));
    let play_icon = if app.snapshot.status == PlaybackStatus::Playing {
        MaterialIcon::Pause
    } else {
        MaterialIcon::Play
    };

    div()
        .relative()
        .size_full()
        .p_3()
        .bg(p.player_bar)
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .child(artwork(thumb, 64.0, 6.0, p))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .w_full()
                        .window_control_area(WindowControlArea::Drag)
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(p.text)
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
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(ghost_icon_btn(
                            "mini_prev",
                            MaterialIcon::SkipPrev,
                            20.0,
                            32.0,
                            false,
                            p,
                            |this, _, cx| this.prev_track(cx),
                            cx,
                        ))
                        .child(ghost_icon_btn(
                            "mini_play",
                            play_icon,
                            24.0,
                            34.0,
                            true,
                            p,
                            |this, _, cx| this.toggle_play_pause(cx),
                            cx,
                        ))
                        .child(ghost_icon_btn(
                            "mini_next",
                            MaterialIcon::SkipNext,
                            20.0,
                            32.0,
                            false,
                            p,
                            |this, _, cx| this.next_track(cx),
                            cx,
                        ))
                        .child(ghost_icon_btn(
                            "mini_expand",
                            MaterialIcon::Expand,
                            18.0,
                            32.0,
                            false,
                            p,
                            |this, window, cx| this.toggle_mini_mode(window, cx),
                            cx,
                        )),
                ),
        )
        .child(
            div()
                .h_full()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_start()
                .child(
                    div()
                        .id("mini_win_min")
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(rgba(0xffffff1a)))
                        .window_control_area(WindowControlArea::Min)
                        .child(material_icon(MaterialIcon::WindowMinimize, 14.0, p.text)),
                )
                .child(
                    div()
                        .id("mini_win_close")
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(rgb(0xe81123)))
                        .window_control_area(WindowControlArea::Close)
                        .child(material_icon(MaterialIcon::Close, 14.0, p.text)),
                ),
        )
}
