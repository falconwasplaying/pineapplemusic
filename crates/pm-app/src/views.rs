//! Native GPUI views for sidebar, browse/search pages, lyrics, equalizer, plugins, and player bar.

use gpui::{
    AnyElement, Context, CursorStyle, Div, ElementId, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, div,
    img, prelude::FluentBuilder, px, relative,
};
use pm_core::config::EQ_BAND_FREQUENCIES_HZ;
use pm_core::{
    AlbumSummary, ArtistSummary, PlaybackStatus, PlaylistSummary, RepeatMode, Track,
    format_duration,
};

use crate::app::PineappleApp;
use crate::components::horizontal_slider;
use crate::icons::{MaterialIcon, material_icon};
use crate::state::{DetailPage, EQ_PRESETS, NavTab};
use crate::theme::{THEME_PRESETS, ThemePalette};

const QUICK_SEARCH_TOPICS: &[&str] = &[
    "Lo-Fi Beats",
    "YOASOBI",
    "Synthwave",
    "Daft Punk",
    "Acoustic Chill",
    "City Pop",
];

fn action_pill(
    id: impl Into<ElementId>,
    icon: Option<MaterialIcon>,
    label: Option<SharedString>,
    active: bool,
    p: ThemePalette,
    on_click: impl Fn(&mut PineappleApp, &mut Window, &mut Context<PineappleApp>) + 'static,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let bg = if active { p.accent } else { p.surface };
    let fg = if active { p.bg } else { p.text };

    let mut el = div()
        .id(id)
        .px(if label.is_some() { px(11.) } else { px(8.) })
        .py_1p5()
        .rounded_md()
        .bg(bg)
        .border_1()
        .border_color(if active { p.accent } else { p.border })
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
            if active {
                s.opacity(0.9)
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

fn pill_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    p: ThemePalette,
    on_click: impl Fn(&mut PineappleApp, &mut Window, &mut Context<PineappleApp>) + 'static,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    action_pill(id, None, Some(label.into()), active, p, on_click, cx)
}

fn icon_pill(
    id: impl Into<ElementId>,
    icon: MaterialIcon,
    label: impl Into<SharedString>,
    active: bool,
    p: ThemePalette,
    on_click: impl Fn(&mut PineappleApp, &mut Window, &mut Context<PineappleApp>) + 'static,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    action_pill(id, Some(icon), Some(label.into()), active, p, on_click, cx)
}

fn icon_button(
    id: impl Into<ElementId>,
    icon: MaterialIcon,
    active: bool,
    p: ThemePalette,
    on_click: impl Fn(&mut PineappleApp, &mut Window, &mut Context<PineappleApp>) + 'static,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    action_pill(id, Some(icon), None, active, p, on_click, cx)
}

fn artwork(url: Option<&str>, size_px: f32, p: ThemePalette) -> AnyElement {
    if let Some(src) = url.filter(|u| !u.is_empty()) {
        img(src.to_owned())
            .size(px(size_px))
            .flex_shrink_0()
            .rounded_md()
            .object_fit(ObjectFit::Cover)
            .bg(p.surface_active)
            .into_any_element()
    } else {
        div()
            .size(px(size_px))
            .flex_shrink_0()
            .rounded_md()
            .bg(p.surface_active)
            .border_1()
            .border_color(p.border)
            .flex()
            .items_center()
            .justify_center()
            .child(material_icon(
                MaterialIcon::MusicNote,
                (size_px * 0.45).clamp(16.0, 44.0),
                p.accent,
            ))
            .into_any_element()
    }
}

fn section_heading(title: impl Into<SharedString>, p: ThemePalette) -> Div {
    div()
        .text_base()
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(p.text)
        .child(title.into())
}

fn render_track_row(
    id_prefix: &str,
    idx: usize,
    track: &Track,
    is_current: bool,
    is_downloading: bool,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let play_track = track.clone();
    let queue_track = track.clone();
    let dl_track = track.clone();
    let thumb = track.best_thumbnail().map(|t| t.url.as_str());
    let subtitle = match &track.album {
        Some(album) => format!("{} • {}", track.artists_display(), album.title),
        None => track.artists_display(),
    };
    let dur = track.duration_display();

    div()
        .id(SharedString::from(format!("{id_prefix}_row_{idx}")))
        .w_full()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(if is_current {
            p.accent_soft
        } else {
            p.surface
        })
        .border_1()
        .border_color(if is_current { p.accent } else { p.border })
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
                .child(artwork(thumb, 42.0, p))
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
        .child(
            div()
                .text_xs()
                .text_color(p.text_muted)
                .w(px(44.))
                .text_right()
                .child(SharedString::from(dur)),
        )
        .child(icon_pill(
            SharedString::from(format!("{id_prefix}_q_{idx}")),
            MaterialIcon::Add,
            "Queue",
            false,
            p,
            move |this, _, cx| this.enqueue_track(queue_track.clone(), cx),
            cx,
        ))
        .child(icon_button(
            SharedString::from(format!("{id_prefix}_dl_{idx}")),
            if is_downloading {
                MaterialIcon::Refresh
            } else {
                MaterialIcon::Download
            },
            false,
            p,
            move |this, _, cx| this.download_track(dl_track.clone(), cx),
            cx,
        ))
}

fn render_album_card(
    id_prefix: &str,
    idx: usize,
    album: &AlbumSummary,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let browse_id = album.browse_id.clone();
    let thumb = album.thumbnails.first().map(|t| t.url.as_str());
    let meta = match (&album.artist, &album.year) {
        (Some(a), Some(y)) => format!("{a} • {y}"),
        (Some(a), None) => a.clone(),
        (None, Some(y)) => y.clone(),
        (None, None) => "Album".to_owned(),
    };

    div()
        .id(SharedString::from(format!("{id_prefix}_alb_{idx}")))
        .w(px(164.))
        .p_3()
        .rounded_lg()
        .bg(p.surface)
        .border_1()
        .border_color(p.border)
        .flex()
        .flex_col()
        .gap_2()
        .cursor(CursorStyle::PointingHand)
        .hover(move |s| s.bg(p.surface_hover))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.open_album(browse_id.clone(), cx);
        }))
        .child(artwork(thumb, 138.0, p))
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .truncate()
                .child(SharedString::from(album.title.clone())),
        )
        .child(
            div()
                .text_xs()
                .text_color(p.text_muted)
                .truncate()
                .child(SharedString::from(meta)),
        )
}

fn render_playlist_card(
    id_prefix: &str,
    idx: usize,
    playlist: &PlaylistSummary,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let browse_id = playlist.browse_id.clone();
    let thumb = playlist.thumbnails.first().map(|t| t.url.as_str());
    let subtitle = playlist
        .author
        .clone()
        .or_else(|| playlist.track_count.clone())
        .unwrap_or_else(|| "Playlist".to_owned());

    div()
        .id(SharedString::from(format!("{id_prefix}_pl_{idx}")))
        .w(px(164.))
        .p_3()
        .rounded_lg()
        .bg(p.surface)
        .border_1()
        .border_color(p.border)
        .flex()
        .flex_col()
        .gap_2()
        .cursor(CursorStyle::PointingHand)
        .hover(move |s| s.bg(p.surface_hover))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.open_playlist(browse_id.clone(), cx);
        }))
        .child(artwork(thumb, 138.0, p))
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .truncate()
                .child(SharedString::from(playlist.title.clone())),
        )
        .child(
            div()
                .text_xs()
                .text_color(p.text_muted)
                .truncate()
                .child(SharedString::from(subtitle)),
        )
}

pub fn render_sidebar(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let enabled_plugins = app
        .plugins_state
        .iter()
        .filter(|(_, enabled)| *enabled)
        .count();

    let mut nav_list = div().flex().flex_col().gap_1();
    for tab in NavTab::ALL {
        let active = app.nav_tab == tab && app.detail_page.is_none();
        let icon_color = if active { p.accent } else { p.text_muted };
        nav_list = nav_list.child(
            div()
                .id(SharedString::from(format!("nav_{}", tab.id_key())))
                .px_3()
                .py_2()
                .rounded_md()
                .bg(if active { p.accent_soft } else { p.sidebar })
                .border_1()
                .border_color(if active { p.accent } else { p.sidebar })
                .flex()
                .flex_row()
                .items_center()
                .gap_2p5()
                .cursor(CursorStyle::PointingHand)
                .hover(move |s| if active { s } else { s.bg(p.surface) })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.nav_tab = tab;
                    this.detail_page = None;
                    cx.notify();
                }))
                .child(material_icon(tab.icon(active), 18.0, icon_color))
                .child(
                    div()
                        .text_sm()
                        .font_weight(if active {
                            gpui::FontWeight::SEMIBOLD
                        } else {
                            gpui::FontWeight::NORMAL
                        })
                        .text_color(if active { p.text } else { p.text_muted })
                        .child(tab.label()),
                ),
        );
    }

    div()
        .w(px(230.))
        .flex_shrink_0()
        .h_full()
        .bg(p.sidebar)
        .border_r_1()
        .border_color(p.border)
        .p_4()
        .flex()
        .flex_col()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2p5()
                        .child(
                            div()
                                .size(px(32.))
                                .rounded_md()
                                .bg(p.accent)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(material_icon(MaterialIcon::MusicNote, 20.0, p.bg)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .child("Pineapple Music"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_muted)
                                        .child("Native GPUI Client"),
                                ),
                        ),
                )
                .child(nav_list),
        )
        .child(
            div()
                .p_3()
                .rounded_md()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(if app.ytm.is_some() {
                            p.success
                        } else if app.ytm_connecting {
                            p.text_muted
                        } else {
                            p.danger
                        })
                        .child(if app.ytm_connecting {
                            "InnerTube: Connecting..."
                        } else if app.ytm.as_ref().is_some_and(|y| y.is_authenticated()) {
                            "InnerTube: Signed In"
                        } else if app.ytm.is_some() {
                            "InnerTube: Anonymous"
                        } else {
                            "InnerTube: Offline"
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_muted)
                        .child(format!(
                            "Queue: {} • Plugins: {enabled_plugins}/{}",
                            app.queue.tracks().len(),
                            app.plugins_state.len()
                        )),
                ),
        )
}

pub fn render_topbar(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;

    div()
        .px_5()
        .py_3()
        .border_b_1()
        .border_color(p.border)
        .bg(p.sidebar)
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .child(div().flex_1().max_w(px(520.)).child(app.search_input.clone()))
        .child(icon_pill(
            "topbar_search",
            MaterialIcon::Search,
            if app.is_searching { "Searching..." } else { "Search" },
            true,
            p,
            |this, _, cx| {
                let query = this.search_input.read(cx).text().to_owned();
                this.submit_search(query, cx);
            },
            cx,
        ))
        .child(div().flex_1())
        .child(icon_button(
            "topbar_refresh",
            MaterialIcon::Refresh,
            false,
            p,
            |this, _, cx| {
                this.load_home();
                this.load_explore();
                cx.notify();
            },
            cx,
        ))
        .child(icon_pill(
            "topbar_theme",
            MaterialIcon::Palette,
            p.name,
            false,
            p,
            |this, _, cx| this.cycle_theme(cx),
            cx,
        ))
        .child(icon_button(
            "topbar_mini",
            MaterialIcon::MiniPlayer,
            false,
            p,
            |this, window, cx| this.toggle_mini_mode(window, cx),
            cx,
        ))
}

pub fn render_main_content(
    app: &PineappleApp,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let p = app.palette;
    let body = if let Some(detail) = &app.detail_page {
        render_detail_page(app, detail, cx).into_any_element()
    } else {
        match app.nav_tab {
            NavTab::Home => render_home_page(app, cx).into_any_element(),
            NavTab::Explore => render_explore_page(app, cx).into_any_element(),
            NavTab::Search => render_search_page(app, cx).into_any_element(),
            NavTab::Queue => render_queue_page(app, cx).into_any_element(),
            NavTab::Lyrics => render_lyrics_page(app, cx).into_any_element(),
            NavTab::Downloads => render_downloads_page(app, cx).into_any_element(),
            NavTab::Equalizer => render_equalizer_page(app, cx).into_any_element(),
            NavTab::Plugins => render_plugins_page(app, cx).into_any_element(),
        }
    };

    div()
        .id("main_scroll_pane")
        .flex_1()
        .min_h_0()
        .overflow_scroll()
        .p_6()
        .bg(p.bg)
        .child(body)
}

fn render_home_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let current_id = app.queue.current_track().map(|t| t.video_id.clone());

    let mut topics_row = div().flex().flex_row().flex_wrap().gap_2();
    for (i, &topic) in QUICK_SEARCH_TOPICS.iter().enumerate() {
        topics_row = topics_row.child(pill_button(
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

    let mut root = div().flex().flex_col().gap_6().child(
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(section_heading("Quick Discovery", p))
            .child(topics_row),
    );

    if app.is_loading_feed && app.home_sections.is_empty() {
        return root.child(
            div()
                .text_sm()
                .text_color(p.text_muted)
                .child("Loading YouTube Music Home shelves..."),
        );
    }

    if app.home_sections.is_empty() {
        return root.child(
            div()
                .p_5()
                .rounded_lg()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .text_sm()
                .text_color(p.text_muted)
                .child("Use Search above or pick a Quick Discovery topic, or open Explore for Charts & New Releases."),
        );
    }

    for (sec_idx, section) in app.home_sections.iter().enumerate() {
        let mut sec_div = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(section_heading(section.title.clone(), p));

        if !section.tracks.is_empty() {
            let mut list = div().flex().flex_col().gap_1p5();
            for (i, track) in section.tracks.iter().take(8).enumerate() {
                list = list.child(render_track_row(
                    &format!("home_{sec_idx}"),
                    i,
                    track,
                    current_id.as_deref() == Some(track.video_id.as_str()),
                    app.downloading_ids.contains(&track.video_id),
                    p,
                    cx,
                ));
            }
            sec_div = sec_div.child(list);
        }
        if !section.albums.is_empty() || !section.playlists.is_empty() {
            let mut cards = div().flex().flex_row().flex_wrap().gap_3();
            for (i, alb) in section.albums.iter().take(6).enumerate() {
                cards = cards.child(render_album_card(&format!("home_{sec_idx}"), i, alb, p, cx));
            }
            for (i, pl) in section.playlists.iter().take(6).enumerate() {
                cards = cards.child(render_playlist_card(&format!("home_{sec_idx}"), i, pl, p, cx));
            }
            sec_div = sec_div.child(cards);
        }
        root = root.child(sec_div);
    }
    root
}

fn render_explore_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let current_id = app.queue.current_track().map(|t| t.video_id.clone());

    let Some(explore) = &app.explore_data else {
        return div()
            .text_sm()
            .text_color(p.text_muted)
            .child("Loading Explore charts and new releases...");
    };

    let mut root = div().flex().flex_col().gap_6();

    if !explore.top_songs.is_empty() {
        let top_songs = explore.top_songs.clone();
        let mut list = div().flex().flex_col().gap_1p5();
        for (i, track) in explore.top_songs.iter().enumerate() {
            list = list.child(render_track_row(
                "explore",
                i,
                track,
                current_id.as_deref() == Some(track.video_id.as_str()),
                app.downloading_ids.contains(&track.video_id),
                p,
                cx,
            ));
        }
        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(section_heading("Top Songs", p))
                        .child(icon_pill(
                            "explore_play_all",
                            MaterialIcon::Play,
                            "Play All",
                            true,
                            p,
                            move |this, _, cx| {
                                this.play_track_list(top_songs.clone(), 0, cx);
                            },
                            cx,
                        )),
                )
                .child(list),
        );
    }

    if !explore.new_releases.is_empty() {
        let mut cards = div().flex().flex_row().flex_wrap().gap_3();
        for (i, alb) in explore.new_releases.iter().enumerate() {
            cards = cards.child(render_album_card("explore", i, alb, p, cx));
        }
        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(section_heading("New Releases", p))
                .child(cards),
        );
    }

    if !explore.moods_and_genres.is_empty() {
        let mut moods = div().flex().flex_row().flex_wrap().gap_2();
        for (i, mood) in explore.moods_and_genres.iter().enumerate() {
            let query = mood.clone();
            moods = moods.child(pill_button(
                SharedString::from(format!("mood_{i}")),
                mood.clone(),
                false,
                p,
                move |this, _, cx| {
                    this.search_input
                        .update(cx, |inp, cx| inp.set_text(query.clone(), cx));
                    this.submit_search(query.clone(), cx);
                },
                cx,
            ));
        }
        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(section_heading("Moods & Genres", p))
                .child(moods),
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
            .child("Type a query in the search bar and press Enter (Ctrl+F).");
    };

    let mut root = div()
        .flex()
        .flex_col()
        .gap_6()
        .child(section_heading(format!("Results for \"{}\"", res.query), p));

    if !res.songs.is_empty() {
        let mut songs_div = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(section_heading("Songs", p));
        for (i, track) in res.songs.iter().enumerate() {
            songs_div = songs_div.child(render_track_row(
                "search",
                i,
                track,
                current_id.as_deref() == Some(track.video_id.as_str()),
                app.downloading_ids.contains(&track.video_id),
                p,
                cx,
            ));
        }
        root = root.child(songs_div);
    }

    if !res.albums.is_empty() {
        let mut cards = div().flex().flex_row().flex_wrap().gap_3();
        for (i, alb) in res.albums.iter().enumerate() {
            cards = cards.child(render_album_card("search", i, alb, p, cx));
        }
        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(section_heading("Albums", p))
                .child(cards),
        );
    }

    if !res.artists.is_empty() {
        let mut cards = div().flex().flex_row().flex_wrap().gap_3();
        for (i, artist) in res.artists.iter().enumerate() {
            cards = cards.child(render_artist_card(i, artist, p, cx));
        }
        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(section_heading("Artists", p))
                .child(cards),
        );
    }

    if !res.playlists.is_empty() {
        let mut cards = div().flex().flex_row().flex_wrap().gap_3();
        for (i, pl) in res.playlists.iter().enumerate() {
            cards = cards.child(render_playlist_card("search", i, pl, p, cx));
        }
        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(section_heading("Playlists", p))
                .child(cards),
        );
    }

    root
}

fn render_artist_card(
    idx: usize,
    artist: &ArtistSummary,
    p: ThemePalette,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let browse_id = artist.browse_id.clone();
    let thumb = artist.thumbnails.first().map(|t| t.url.as_str());

    div()
        .id(SharedString::from(format!("artist_card_{idx}")))
        .w(px(164.))
        .p_3()
        .rounded_lg()
        .bg(p.surface)
        .border_1()
        .border_color(p.border)
        .flex()
        .flex_col()
        .gap_2()
        .cursor(CursorStyle::PointingHand)
        .hover(move |s| s.bg(p.surface_hover))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.open_artist(browse_id.clone(), cx);
        }))
        .child(artwork(thumb, 138.0, p))
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .truncate()
                .child(SharedString::from(artist.name.clone())),
        )
        .child(
            div()
                .text_xs()
                .text_color(p.text_muted)
                .truncate()
                .child(SharedString::from(
                    artist.subscribers.clone().unwrap_or_else(|| "Artist".to_owned()),
                )),
        )
}

fn render_detail_page(
    app: &PineappleApp,
    detail: &DetailPage,
    cx: &mut Context<PineappleApp>,
) -> impl IntoElement {
    let p = app.palette;
    let current_id = app.queue.current_track().map(|t| t.video_id.clone());

    let (title, subtitle, thumb, tracks) = match detail {
        DetailPage::Album(a) => (
            a.summary.title.clone(),
            a.summary.artist.clone().unwrap_or_else(|| "Album".to_owned()),
            a.summary.thumbnails.first().map(|t| t.url.as_str()),
            a.tracks.clone(),
        ),
        DetailPage::Artist(a) => (
            a.summary.name.clone(),
            a.summary
                .subscribers
                .clone()
                .unwrap_or_else(|| "Artist".to_owned()),
            a.summary.thumbnails.first().map(|t| t.url.as_str()),
            a.top_songs.clone(),
        ),
        DetailPage::Playlist(pl) => (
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
    let mut track_list = div().flex().flex_col().gap_1p5();
    for (i, track) in tracks.iter().enumerate() {
        track_list = track_list.child(render_track_row(
            "detail",
            i,
            track,
            current_id.as_deref() == Some(track.video_id.as_str()),
            app.downloading_ids.contains(&track.video_id),
            p,
            cx,
        ));
    }

    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .child(icon_pill(
                    "detail_back",
                    MaterialIcon::Back,
                    "Back",
                    false,
                    p,
                    |this, _, cx| {
                        this.detail_page = None;
                        cx.notify();
                    },
                    cx,
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_4()
                .child(artwork(thumb, 112.0, p))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(section_heading(title, p))
                        .child(div().text_sm().text_color(p.text_muted).child(subtitle))
                        .child(icon_pill(
                            "detail_play_all",
                            MaterialIcon::Play,
                            "Play All",
                            true,
                            p,
                            move |this, _, cx| {
                                this.play_track_list(play_all_tracks.clone(), 0, cx);
                            },
                            cx,
                        )),
                ),
        )
        .child(track_list)
}

fn render_queue_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let tracks = app.queue.tracks();
    let cur = app.queue.current_index();

    let mut root = div()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_heading(format!("Playback Queue ({})", tracks.len()), p))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(icon_pill(
                            "queue_fill_radio",
                            MaterialIcon::Radio,
                            "Fill Radio",
                            true,
                            p,
                            |this, _, cx| this.fill_radio_from_current(cx),
                            cx,
                        ))
                        .child(icon_pill(
                            "queue_clear",
                            MaterialIcon::Delete,
                            "Clear",
                            false,
                            p,
                            |this, _, cx| {
                                this.queue.clear();
                                this.audio.stop();
                                this.snapshot.track = None;
                                this.snapshot.status = PlaybackStatus::Stopped;
                                cx.notify();
                            },
                            cx,
                        )),
                ),
        );

    if tracks.is_empty() {
        return root.child(
            div()
                .text_sm()
                .text_color(p.text_muted)
                .child("Queue is empty. Play or enqueue any track from Home, Explore, or Search."),
        );
    }

    for (i, track) in tracks.iter().enumerate() {
        let is_active = cur == Some(i);
        root = root.child(
            div()
                .id(SharedString::from(format!("q_item_{i}")))
                .px_3()
                .py_2()
                .rounded_md()
                .bg(if is_active { p.accent_soft } else { p.surface })
                .border_1()
                .border_color(if is_active { p.accent } else { p.border })
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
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
                        .child(
                            div()
                                .w(px(24.))
                                .text_xs()
                                .text_color(if is_active { p.accent } else { p.text_muted })
                                .child(format!("{}", i + 1)),
                        )
                        .child(artwork(track.best_thumbnail().map(|t| t.url.as_str()), 36.0, p))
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
                .child(icon_button(
                    SharedString::from(format!("q_rem_{i}")),
                    MaterialIcon::Delete,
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

    root
}

fn render_lyrics_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let Some((_, lyrics)) = &app.lyrics else {
        return div()
            .flex()
            .flex_col()
            .gap_3()
            .child(section_heading("Lyrics", p))
            .child(
                div()
                    .text_sm()
                    .text_color(p.text_muted)
                    .child("Play a track with the Synced Lyrics plugin enabled to view time-synced or plain lyrics."),
            );
    };

    let active_idx = lyrics.active_line_at(app.snapshot.position);
    let mut root = div().flex().flex_col().gap_3().child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(section_heading("Lyrics", p))
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_muted)
                    .child(SharedString::from(format!("Source: {}", lyrics.source))),
            ),
    );

    if lyrics.is_synced && !lyrics.lines.is_empty() {
        for (i, line) in lyrics.lines.iter().enumerate() {
            let is_active = active_idx == Some(i);
            let start = line.start;
            let text = if line.text.is_empty() {
                "♪".to_owned()
            } else {
                line.text.clone()
            };
            root = root.child(
                div()
                    .id(SharedString::from(format!("lyric_line_{i}")))
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .bg(if is_active { p.accent_soft } else { p.bg })
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| s.bg(p.surface))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.seek_to(start);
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
                            .text_color(if is_active { p.accent } else { p.text_muted })
                            .child(SharedString::from(text)),
                    ),
            );
        }
        return root;
    }

    if let Some(plain) = &lyrics.plain {
        return root.child(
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

    root
}

fn render_downloads_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let folder = app.config.resolved_downloads_dir();

    let mut root = div()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_heading(
                    format!("Offline Downloads ({})", app.downloads.len()),
                    p,
                ))
                .child(icon_pill(
                    "dl_refresh",
                    MaterialIcon::Refresh,
                    "Rescan Folder",
                    false,
                    p,
                    |this, _, cx| {
                        this.downloads =
                            pm_plugins::list_downloaded_files(&this.config.resolved_downloads_dir());
                        cx.notify();
                    },
                    cx,
                )),
        )
        .child(
            div()
                .text_xs()
                .text_color(p.text_muted)
                .child(SharedString::from(format!("Folder: {}", folder.display()))),
        );

    if app.downloads.is_empty() {
        return root.child(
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
        root = root.child(
            div()
                .id(SharedString::from(format!("dl_item_{i}")))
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
                .child(icon_pill(
                    SharedString::from(format!("dl_play_{i}")),
                    MaterialIcon::Play,
                    "Play",
                    true,
                    p,
                    move |this, _, cx| this.play_local_file(play_path.clone(), cx),
                    cx,
                )),
        );
    }

    root
}

fn render_equalizer_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let audio_cfg = &app.config.audio;
    let spectrum = app.snapshot.spectrum;

    let mut presets_row = div().flex().flex_row().flex_wrap().gap_2();
    for (idx, preset) in EQ_PRESETS.iter().enumerate() {
        presets_row = presets_row.child(pill_button(
            SharedString::from(format!("eq_preset_{idx}")),
            preset.name,
            false,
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
        .child(icon_pill(
            "dsp_compressor",
            if audio_cfg.compressor_enabled {
                MaterialIcon::Check
            } else {
                MaterialIcon::Tune
            },
            if audio_cfg.compressor_enabled {
                "Compressor: ON"
            } else {
                "Compressor: OFF"
            },
            audio_cfg.compressor_enabled,
            p,
            |this, _, cx| this.toggle_compressor(cx),
            cx,
        ))
        .child(icon_pill(
            "dsp_skip_silences",
            if audio_cfg.skip_silences {
                MaterialIcon::Check
            } else {
                MaterialIcon::Tune
            },
            if audio_cfg.skip_silences {
                "Skip Silences: ON"
            } else {
                "Skip Silences: OFF"
            },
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
        dsp_row = dsp_row.child(pill_button(
            SharedString::from(format!("dsp_xfade_{ms}")),
            label,
            audio_cfg.crossfade_ms == ms,
            p,
            move |this, _, cx| this.set_crossfade_ms(ms, cx),
            cx,
        ));
    }

    div()
        .flex()
        .flex_col()
        .gap_6()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_heading("Equalizer & Audio DSP", p))
                .child(icon_pill(
                    "eq_master_toggle",
                    MaterialIcon::Tune,
                    if audio_cfg.eq_enabled {
                        "EQ: ON"
                    } else {
                        "EQ: OFF"
                    },
                    audio_cfg.eq_enabled,
                    p,
                    |this, _, cx| this.toggle_eq_enabled(cx),
                    cx,
                )),
        )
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
                .child(section_heading("Pear Audio Enhancements", p))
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
                .child(section_heading("Live Spectrum Visualizer", p))
                .child(
                    div()
                        .h(px(96.))
                        .flex()
                        .flex_row()
                        .items_end()
                        .gap_1p5()
                        .children(spectrum.into_iter().map(|level| {
                            let pct = level.clamp(0.05, 1.0);
                            div()
                                .flex_1()
                                .h(relative(pct))
                                .rounded_t_sm()
                                .bg(p.accent)
                        })),
                ),
        )
}

fn render_plugins_page(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;

    let mut plugins_box = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(section_heading("Plugins (Pear Architecture)", p));
    for (meta, enabled) in &app.plugins_state {
        let id = meta.id;
        let is_enabled = *enabled;
        plugins_box = plugins_box.child(
            div()
                .p_3p5()
                .rounded_lg()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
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
                .child(icon_pill(
                    SharedString::from(format!("plugin_toggle_{id}")),
                    if is_enabled {
                        MaterialIcon::Check
                    } else {
                        MaterialIcon::Plugins
                    },
                    if is_enabled { "Enabled" } else { "Disabled" },
                    is_enabled,
                    p,
                    move |this, _, cx| this.toggle_plugin(id, cx),
                    cx,
                )),
        );
    }

    let mut themes_row = div().flex().flex_row().flex_wrap().gap_2();
    for (i, &preset) in THEME_PRESETS.iter().enumerate() {
        themes_row = themes_row.child(icon_pill(
            SharedString::from(format!("theme_preset_{i}")),
            MaterialIcon::Palette,
            preset,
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
                .child(section_heading("Theme Presets", p))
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
                .child(section_heading("YouTube Music Account (Optional)", p))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().child(app.cookie_input.clone()))
                        .child(icon_pill(
                            "auth_cookie_apply",
                            MaterialIcon::Key,
                            "Use Cookie",
                            false,
                            p,
                            |this, _, cx| this.apply_cookie_auth(cx),
                            cx,
                        ))
                        .child(icon_pill(
                            "auth_oauth_start",
                            MaterialIcon::Key,
                            "OAuth Device Code",
                            true,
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
                            .child(icon_pill(
                                "auth_oauth_poll",
                                MaterialIcon::Check,
                                "Complete Sign-In",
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
                .child(section_heading("ListenBrainz Scrobbler Token", p))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().child(app.scrobble_token_input.clone()))
                        .child(icon_pill(
                            "scrobbler_save",
                            MaterialIcon::Save,
                            "Save Token",
                            false,
                            p,
                            |this, _, cx| this.save_scrobbler_token(cx),
                            cx,
                        )),
                ),
        )
}

pub fn render_player_bar(app: &PineappleApp, cx: &mut Context<PineappleApp>) -> impl IntoElement {
    let p = app.palette;
    let track = app.snapshot.track.as_ref();
    let title = track
        .map(|t| t.title.clone())
        .unwrap_or_else(|| "Nothing playing".to_owned());
    let artist = track
        .map(|t| t.artists_display())
        .unwrap_or_else(|| "Search or pick a song to start".to_owned());
    let thumb = track.and_then(|t| t.best_thumbnail().map(|th| th.url.as_str()));

    let total_secs = app
        .snapshot
        .duration
        .map(|d| d.as_secs_f32())
        .unwrap_or(0.0);
    let pos_secs = app.snapshot.position.as_secs_f32();
    let progress = if total_secs > 0.0 {
        (pos_secs / total_secs).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let play_icon = match app.snapshot.status {
        PlaybackStatus::Playing => MaterialIcon::Pause,
        PlaybackStatus::Loading => MaterialIcon::Refresh,
        PlaybackStatus::Paused | PlaybackStatus::Stopped => MaterialIcon::Play,
    };
    let repeat_icon = match app.snapshot.repeat {
        RepeatMode::One => MaterialIcon::RepeatOne,
        RepeatMode::Off | RepeatMode::All => MaterialIcon::Repeat,
    };

    let app_for_seek = cx.entity();
    let seek_total = app.snapshot.duration;
    let app_for_vol = cx.entity();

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
                            app.snapshot.shuffle,
                            p,
                            |this, _, cx| this.toggle_shuffle(cx),
                            cx,
                        ))
                        .child(icon_button(
                            "bar_prev",
                            MaterialIcon::SkipPrev,
                            false,
                            p,
                            |this, _, cx| this.prev_track(cx),
                            cx,
                        ))
                        .child(icon_button(
                            "bar_play",
                            play_icon,
                            true,
                            p,
                            |this, _, cx| this.toggle_play_pause(cx),
                            cx,
                        ))
                        .child(icon_button(
                            "bar_next",
                            MaterialIcon::SkipNext,
                            false,
                            p,
                            |this, _, cx| this.next_track(cx),
                            cx,
                        ))
                        .child(icon_button(
                            "bar_repeat",
                            repeat_icon,
                            app.snapshot.repeat != RepeatMode::Off,
                            p,
                            |this, _, cx| this.cycle_repeat(cx),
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
                                .child(SharedString::from(format_duration(app.snapshot.position))),
                        )
                        .child(div().flex_1().child(horizontal_slider(
                            "bar_seek_slider",
                            app.seek_slider.clone(),
                            progress,
                            p,
                            move |ratio, _, cx| {
                                if let Some(total) = seek_total {
                                    let target = total.mul_f32(ratio.clamp(0.0, 1.0));
                                    app_for_seek.update(cx, |this, cx| {
                                        this.seek_to(target);
                                        cx.notify();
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
                                    app.snapshot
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
                    if app.snapshot.muted {
                        MaterialIcon::VolumeOff
                    } else {
                        MaterialIcon::VolumeUp
                    },
                    app.snapshot.muted,
                    p,
                    |this, _, cx| this.toggle_mute(cx),
                    cx,
                ))
                .child(div().flex_1().child(horizontal_slider(
                    "bar_volume_slider",
                    app.volume_slider.clone(),
                    if app.snapshot.muted {
                        0.0
                    } else {
                        app.snapshot.volume
                    },
                    p,
                    move |ratio, _, cx| {
                        app_for_vol.update(cx, |this, cx| {
                            this.set_volume(ratio, cx);
                        });
                    },
                )))
                .child(icon_button(
                    "bar_lyrics",
                    if app.nav_tab == NavTab::Lyrics {
                        MaterialIcon::LyricsFilled
                    } else {
                        MaterialIcon::Lyrics
                    },
                    app.nav_tab == NavTab::Lyrics,
                    p,
                    |this, _, cx| {
                        this.nav_tab = NavTab::Lyrics;
                        this.detail_page = None;
                        cx.notify();
                    },
                    cx,
                )),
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
        .size_full()
        .p_3()
        .bg(p.player_bar)
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .child(artwork(thumb, 64.0, p))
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
                        .font_weight(gpui::FontWeight::BOLD)
                        .truncate()
                        .child(SharedString::from(title)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_muted)
                        .truncate()
                        .child(SharedString::from(artist)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_1p5()
                        .child(icon_button(
                            "mini_prev",
                            MaterialIcon::SkipPrev,
                            false,
                            p,
                            |this, _, cx| this.prev_track(cx),
                            cx,
                        ))
                        .child(icon_button(
                            "mini_play",
                            play_icon,
                            true,
                            p,
                            |this, _, cx| this.toggle_play_pause(cx),
                            cx,
                        ))
                        .child(icon_button(
                            "mini_next",
                            MaterialIcon::SkipNext,
                            false,
                            p,
                            |this, _, cx| this.next_track(cx),
                            cx,
                        ))
                        .child(icon_button(
                            "mini_expand",
                            MaterialIcon::Expand,
                            false,
                            p,
                            |this, window, cx| this.toggle_mini_mode(window, cx),
                            cx,
                        )),
                ),
        )
}
