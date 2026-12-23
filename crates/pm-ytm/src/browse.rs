//! Lossless parser for YouTube Music `WEB_REMIX` (`/browse` and `/next`) JSON responses.
//!
//! Avoids `innertube-rs`'s lossy `HomeFeed`/`Explore` flattening so shelves, ordering,
//! subtitles, straplines, videos, mood/genre buttons, `"More"`/`"Play all"` actions, and
//! continuation tokens match `music.youtube.com` verbatim.

use pm_core::{
    AlbumRef, ArtistRef, BrowseAction, BrowseItem, BrowsePage, BrowseShelf, BrowseTarget,
    HomeChip, ShelfLayout, Thumbnail, Track,
};
use serde_json::Value;

use crate::convert::{is_playable_video_id, parse_duration_str};

fn join_runs(val: Option<&Value>) -> Option<String> {
    let val = val?;
    if let Some(simple) = val.get("simpleText").and_then(Value::as_str) {
        let trimmed = simple.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    if let Some(runs) = val.get("runs").and_then(Value::as_array) {
        let mut out = String::new();
        for run in runs {
            if let Some(text) = run.get("text").and_then(Value::as_str) {
                out.push_str(text);
            }
        }
        let trimmed = out.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    None
}

fn extract_thumbnails(val: Option<&Value>) -> Vec<Thumbnail> {
    let Some(list) = val.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut thumbs: Vec<Thumbnail> = list
        .iter()
        .filter_map(|t| {
            let url = t.get("url").and_then(Value::as_str)?.trim();
            if url.is_empty() {
                return None;
            }
            Some(Thumbnail {
                url: url.to_owned(),
                width: t.get("width").and_then(Value::as_u64).unwrap_or(0) as u32,
                height: t.get("height").and_then(Value::as_u64).unwrap_or(0) as u32,
            })
        })
        .collect();
    // Place largest thumbnail first since UI helpers pick `thumbnails.first()`.
    thumbs.sort_by_key(|t| std::cmp::Reverse(u64::from(t.width).saturating_mul(u64::from(t.height))));
    thumbs
}

fn extract_background_url(raw: &Value) -> Option<String> {
    let thumbs = raw
        .pointer("/background/musicThumbnailRenderer/thumbnail/thumbnails")
        .and_then(Value::as_array)?;
    thumbs
        .iter()
        .filter_map(|t| {
            let url = t.get("url").and_then(Value::as_str)?.trim();
            if url.is_empty() {
                return None;
            }
            let w = t.get("width").and_then(Value::as_u64).unwrap_or(0);
            let h = t.get("height").and_then(Value::as_u64).unwrap_or(0);
            Some((w.saturating_mul(h), url.to_owned()))
        })
        .max_by_key(|(area, _)| *area)
        .map(|(_, url)| url)
}

fn extract_chips(raw: &Value) -> Vec<HomeChip> {
    let Some(chips) = raw
        .pointer(
            "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/header/chipCloudRenderer/chips",
        )
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    chips
        .iter()
        .filter_map(|entry| {
            let chip = entry.get("chipCloudChipRenderer")?;
            let label = join_runs(chip.get("text"))?;
            let params = chip
                .pointer("/navigationEndpoint/browseEndpoint/params")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let is_selected = chip
                .get("isSelected")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Some(HomeChip {
                label,
                params,
                is_selected,
            })
        })
        .collect()
}

fn extract_video_type(endpoint: Option<&Value>) -> Option<&str> {
    endpoint?
        .pointer(
            "/watchEndpoint/watchEndpointMusicSupportedConfigs/watchEndpointMusicConfig/musicVideoType",
        )
        .and_then(Value::as_str)
}

fn is_video_music_type(music_video_type: Option<&str>) -> bool {
    matches!(
        music_video_type,
        Some("MUSIC_VIDEO_TYPE_OMV" | "MUSIC_VIDEO_TYPE_UGC" | "MUSIC_VIDEO_TYPE_EPISODE")
    )
}

fn extract_browse_target(nav: Option<&Value>) -> Option<BrowseTarget> {
    let nav = nav?;
    if let Some(watch) = nav.get("watchEndpoint") {
        let video_id = watch.get("videoId").and_then(Value::as_str)?;
        if is_playable_video_id(video_id) {
            let playlist_id = watch
                .get("playlistId")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            return Some(BrowseTarget::Video {
                video_id: video_id.to_owned(),
                playlist_id,
            });
        }
    }
    if let Some(watch_pl) = nav.get("watchPlaylistEndpoint") {
        if let Some(playlist_id) = watch_pl.get("playlistId").and_then(Value::as_str) {
            let params = watch_pl
                .get("params")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            return Some(BrowseTarget::WatchPlaylist {
                playlist_id: playlist_id.to_owned(),
                params,
            });
        }
    }
    if let Some(browse) = nav.get("browseEndpoint") {
        let browse_id = browse.get("browseId").and_then(Value::as_str)?;
        let params = browse
            .get("params")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let page_type = browse
            .pointer("/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
            .and_then(Value::as_str);

        return Some(match page_type {
            Some("MUSIC_PAGE_TYPE_ALBUM" | "MUSIC_PAGE_TYPE_AUDIOBOOK") => BrowseTarget::Album {
                browse_id: browse_id.to_owned(),
            },
            Some("MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL") => {
                BrowseTarget::Artist {
                    browse_id: browse_id.to_owned(),
                }
            }
            Some("MUSIC_PAGE_TYPE_PLAYLIST") => BrowseTarget::Playlist {
                browse_id: browse_id.to_owned(),
            },
            _ if browse_id.starts_with("MPREb_") => BrowseTarget::Album {
                browse_id: browse_id.to_owned(),
            },
            _ if browse_id.starts_with("UC") => BrowseTarget::Artist {
                browse_id: browse_id.to_owned(),
            },
            _ if browse_id.starts_with("VL")
                || browse_id.starts_with("PL")
                || browse_id.starts_with("RDCLAK") =>
            {
                BrowseTarget::Playlist {
                    browse_id: browse_id.to_owned(),
                }
            }
            _ => BrowseTarget::Page {
                browse_id: browse_id.to_owned(),
                params,
            },
        });
    }
    None
}

fn parse_action_button(header: Option<&Value>) -> Option<BrowseAction> {
    let btn = header?
        .pointer("/moreContentButton/buttonRenderer")
        .or_else(|| header?.pointer("/playAllButton/buttonRenderer"))
        .or_else(|| header?.pointer("/button/buttonRenderer"))?;
    let label = join_runs(btn.get("text"))?;
    let target = extract_browse_target(
        btn.get("navigationEndpoint")
            .or_else(|| btn.get("command")),
    )?;
    Some(BrowseAction { label, target })
}

fn is_explicit_badges(val: Option<&Value>) -> bool {
    val.and_then(Value::as_array).is_some_and(|badges| {
        badges.iter().any(|b| {
            b.pointer("/musicInlineBadgeRenderer/icon/iconType")
                .and_then(Value::as_str)
                == Some("MUSIC_EXPLICIT_BADGE")
        })
    })
}

fn parse_responsive_item(item: &Value) -> Option<BrowseItem> {
    let flex = item.get("flexColumns").and_then(Value::as_array)?;
    let col0_runs = flex
        .first()
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs"))
        .and_then(Value::as_array);
    let title = flex
        .first()
        .and_then(|c| join_runs(c.pointer("/musicResponsiveListItemFlexColumnRenderer/text")))?;

    let mut sub_parts = Vec::new();
    let mut artists = Vec::new();
    let mut album: Option<AlbumRef> = None;
    let mut duration = None;
    for col in flex.iter().skip(1) {
        let text_val = col.pointer("/musicResponsiveListItemFlexColumnRenderer/text");
        if let Some(text) = join_runs(text_val) {
            sub_parts.push(text);
        }
        if let Some(runs) = text_val.and_then(|t| t.get("runs")).and_then(Value::as_array) {
            for run in runs {
                let run_text = run.get("text").and_then(Value::as_str).unwrap_or("").trim();
                if run_text.is_empty() || run_text == "•" || run_text == "&" || run_text == "," {
                    continue;
                }
                if let Some(target) = extract_browse_target(run.get("navigationEndpoint")) {
                    match target {
                        BrowseTarget::Artist { browse_id } => {
                            artists.push(ArtistRef {
                                id: Some(browse_id),
                                name: run_text.to_owned(),
                            });
                        }
                        BrowseTarget::Album { browse_id } if album.is_none() => {
                            album = Some(AlbumRef {
                                id: Some(browse_id),
                                title: run_text.to_owned(),
                            });
                        }
                        _ => {}
                    }
                } else if duration.is_none() {
                    duration = parse_duration_str(run_text);
                }
            }
        }
    }
    if duration.is_none() {
        duration = item
            .pointer("/fixedColumns/0/musicResponsiveListItemFixedColumnRenderer/text")
            .and_then(|v| join_runs(Some(v)))
            .and_then(|s| parse_duration_str(&s));
    }

    let subtitle = sub_parts.join(" • ");
    let thumbnails = extract_thumbnails(
        item.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails"),
    );
    let is_explicit = is_explicit_badges(item.get("badges"));

    let overlay_nav = item.pointer(
        "/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint",
    );
    let title_nav = col0_runs
        .and_then(|r| r.first())
        .and_then(|r| r.get("navigationEndpoint"));
    let nav = overlay_nav
        .or(title_nav)
        .or_else(|| item.get("navigationEndpoint"));
    let is_video = is_video_music_type(extract_video_type(nav));

    let video_id = item
        .pointer("/playlistItemData/videoId")
        .and_then(Value::as_str)
        .or_else(|| {
            overlay_nav
                .and_then(|n| n.pointer("/watchEndpoint/videoId"))
                .and_then(Value::as_str)
        })
        .or_else(|| {
            title_nav
                .and_then(|n| n.pointer("/watchEndpoint/videoId"))
                .and_then(Value::as_str)
        })
        .filter(|id| is_playable_video_id(id));

    if let Some(video_id) = video_id {
        if artists.is_empty() {
            if let Some(first_seg) = sub_parts
                .first()
                .and_then(|s| s.split('•').next())
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "Song" && *s != "Video")
            {
                artists.push(ArtistRef {
                    id: None,
                    name: first_seg.to_owned(),
                });
            }
        }
        let playlist_id = nav
            .and_then(|n| n.pointer("/watchEndpoint/playlistId"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        return Some(BrowseItem::Track {
            track: Track {
                video_id: video_id.to_owned(),
                title,
                artists,
                album,
                duration,
                thumbnails,
                is_explicit,
            },
            subtitle,
            is_video,
            playlist_id,
        });
    }

    let target = extract_browse_target(item.get("navigationEndpoint").or(title_nav).or(overlay_nav))?;
    let is_artist = matches!(target, BrowseTarget::Artist { .. });
    Some(BrowseItem::Card {
        title,
        subtitle,
        target,
        thumbnails,
        is_artist,
        is_video,
    })
}

fn parse_two_row_item(item: &Value) -> Option<BrowseItem> {
    let title = join_runs(item.get("title"))?;
    let subtitle = join_runs(item.get("subtitle")).unwrap_or_default();
    let thumbnails = extract_thumbnails(
        item.pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails"),
    );
    let nav = item.get("navigationEndpoint").or_else(|| {
        item.pointer(
            "/thumbnailOverlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint",
        )
    });
    let target = extract_browse_target(nav)?;
    let aspect = item.get("aspectRatio").and_then(Value::as_str).unwrap_or("");
    let is_video = aspect.contains("16_9") || is_video_music_type(extract_video_type(nav));
    let is_artist = matches!(target, BrowseTarget::Artist { .. });

    Some(BrowseItem::Card {
        title,
        subtitle,
        target,
        thumbnails,
        is_artist,
        is_video,
    })
}

fn parse_multi_row_item(item: &Value) -> Option<BrowseItem> {
    let title = join_runs(item.get("title"))?;
    let subtitle = join_runs(item.get("subtitle"))
        .or_else(|| join_runs(item.get("description")))
        .unwrap_or_default();
    let thumbnails = extract_thumbnails(
        item.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails"),
    );
    let nav = item.get("onTap").or_else(|| {
        item.pointer(
            "/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint",
        )
    });
    let target = extract_browse_target(nav)?;
    if let BrowseTarget::Video {
        video_id,
        playlist_id,
    } = target
    {
        return Some(BrowseItem::Track {
            track: Track {
                video_id,
                title,
                artists: Vec::new(),
                album: None,
                duration: None,
                thumbnails,
                is_explicit: false,
            },
            subtitle,
            is_video: is_video_music_type(extract_video_type(nav)),
            playlist_id,
        });
    }
    let is_artist = matches!(target, BrowseTarget::Artist { .. });
    Some(BrowseItem::Card {
        title,
        subtitle,
        target,
        thumbnails,
        is_artist,
        is_video: false,
    })
}

fn parse_nav_button(item: &Value) -> Option<BrowseItem> {
    let label = join_runs(item.get("buttonText"))?;
    let browse = item.pointer("/clickCommand/browseEndpoint")?;
    let browse_id = browse.get("browseId").and_then(Value::as_str)?.to_owned();
    let params = browse
        .get("params")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let accent_rgb = item
        .pointer("/solid/leftStripeColor")
        .and_then(Value::as_u64)
        .map(|argb| (argb as u32) & 0x00FF_FFFF)
        .unwrap_or(0xFF0033);
    let icon_type = item
        .pointer("/iconStyle/icon/iconType")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    Some(BrowseItem::NavButton {
        label,
        accent_rgb,
        browse_id,
        params,
        icon_type,
    })
}

fn parse_item(raw: &Value) -> Option<BrowseItem> {
    if let Some(r) = raw.get("musicResponsiveListItemRenderer") {
        return parse_responsive_item(r);
    }
    if let Some(r) = raw.get("musicTwoRowItemRenderer") {
        return parse_two_row_item(r);
    }
    if let Some(r) = raw.get("musicMultiRowListItemRenderer") {
        return parse_multi_row_item(r);
    }
    if let Some(r) = raw.get("musicNavigationButtonRenderer") {
        return parse_nav_button(r);
    }
    None
}

fn parse_u64_field(val: Option<&Value>) -> Option<usize> {
    let val = val?;
    val.as_u64()
        .map(|n| n as usize)
        .or_else(|| val.as_str().and_then(|s| s.parse::<usize>().ok()))
}

fn parse_shelf(sec: &Value) -> Option<BrowseShelf> {
    if let Some(carousel) = sec.get("musicCarouselShelfRenderer") {
        let header = carousel.pointer("/header/musicCarouselShelfBasicHeaderRenderer");
        let title = header.and_then(|h| join_runs(h.get("title")));
        let strapline = header.and_then(|h| join_runs(h.get("strapline")));
        let action = parse_action_button(header);
        let items: Vec<BrowseItem> = carousel
            .get("contents")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(parse_item)
            .collect();
        if items.is_empty() {
            return None;
        }
        let all_nav = items
            .iter()
            .all(|i| matches!(i, BrowseItem::NavButton { .. }));
        let has_tracks = items.iter().any(|i| matches!(i, BrowseItem::Track { .. }));
        let num_rows = parse_u64_field(carousel.get("numItemsPerColumn")).unwrap_or(1);
        let layout = if all_nav {
            ShelfLayout::NavigationGrid
        } else if has_tracks && num_rows >= 2 {
            ShelfLayout::TrackColumns {
                rows_per_column: num_rows,
            }
        } else if items.iter().all(|i| matches!(i, BrowseItem::Track { .. })) {
            ShelfLayout::List
        } else {
            ShelfLayout::Carousel
        };
        return Some(BrowseShelf {
            title,
            strapline,
            layout,
            items,
            action,
        });
    }

    if let Some(shelf) = sec.get("musicShelfRenderer") {
        let header = shelf.pointer("/header/musicShelfHeaderRenderer");
        let title = header
            .and_then(|h| join_runs(h.get("title")))
            .or_else(|| join_runs(shelf.get("title")));
        let strapline = header.and_then(|h| join_runs(h.get("strapline")));
        let action = parse_action_button(header).or_else(|| {
            let bottom_btn = shelf.pointer("/bottomEndpoint")?;
            let text = join_runs(shelf.get("bottomText"))?;
            let target = extract_browse_target(Some(bottom_btn))?;
            Some(BrowseAction { label: text, target })
        });
        let items: Vec<BrowseItem> = shelf
            .get("contents")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(parse_item)
            .collect();
        if items.is_empty() {
            return None;
        }
        return Some(BrowseShelf {
            title,
            strapline,
            layout: ShelfLayout::List,
            items,
            action,
        });
    }

    if let Some(grid) = sec.get("gridRenderer") {
        let title = grid
            .pointer("/header/gridHeaderRenderer/title")
            .and_then(|v| join_runs(Some(v)));
        let items: Vec<BrowseItem> = grid
            .get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(parse_item)
            .collect();
        if items.is_empty() {
            return None;
        }
        let all_nav = items
            .iter()
            .all(|i| matches!(i, BrowseItem::NavButton { .. }));
        let layout = if all_nav {
            ShelfLayout::NavigationGrid
        } else {
            ShelfLayout::CardGrid
        };
        return Some(BrowseShelf {
            title,
            strapline: None,
            layout,
            items,
            action: None,
        });
    }

    None
}

fn extract_continuation_token(raw: &Value, sections: &[Value]) -> Option<String> {
    raw.pointer(
        "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/continuations/0/nextContinuationData/continuation",
    )
    .or_else(|| {
        raw.pointer(
            "/continuationContents/sectionListContinuation/continuations/0/nextContinuationData/continuation",
        )
    })
    .and_then(Value::as_str)
    .map(ToOwned::to_owned)
    .or_else(|| {
        sections.iter().rev().find_map(|s| {
            s.pointer("/continuationItemRenderer/continuationEndpoint/continuationCommand/token")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        })
    })
}

/// Parses an initial or continuation YouTube Music `/browse` response without dropping shelves,
/// subtitles, mood/genre tiles, videos, or continuation tokens.
pub fn parse_browse_page(browse_id: &str, raw: &Value) -> BrowsePage {
    let title = raw
        .pointer("/header/musicHeaderRenderer/title")
        .or_else(|| raw.pointer("/header/musicVisualHeaderRenderer/title"))
        .and_then(|v| join_runs(Some(v)));

    let sections = raw
        .pointer(
            "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents",
        )
        .or_else(|| raw.pointer("/continuationContents/sectionListContinuation/contents"))
        .or_else(|| raw.pointer("/onResponseReceivedActions/0/appendContinuationItemsAction/continuationItems"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let shelves = sections.iter().filter_map(parse_shelf).collect();
    let continuation = extract_continuation_token(raw, sections);

    BrowsePage {
        browse_id: browse_id.to_owned(),
        title,
        chips: extract_chips(raw),
        background_url: extract_background_url(raw),
        shelves,
        continuation,
    }
}

/// Parses `YTMUSIC` `/next` `playlistPanelVideoRenderer` rows for auto-radio / Quick Mix playback.
pub fn parse_watch_playlist_tracks(raw: &Value) -> Vec<Track> {
    let Some(contents) = raw
        .pointer(
            "/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs/0/tabRenderer/content/musicQueueRenderer/content/playlistPanelRenderer/contents",
        )
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    contents
        .iter()
        .filter_map(|entry| {
            let item = entry.get("playlistPanelVideoRenderer")?;
            let video_id = item.get("videoId").and_then(Value::as_str)?;
            if !is_playable_video_id(video_id) {
                return None;
            }
            let title = join_runs(item.get("title"))?;
            let mut artists = Vec::new();
            let mut album = None;
            if let Some(runs) = item
                .pointer("/longBylineText/runs")
                .or_else(|| item.pointer("/shortBylineText/runs"))
                .and_then(Value::as_array)
            {
                for run in runs {
                    let text = run.get("text").and_then(Value::as_str).unwrap_or("").trim();
                    if text.is_empty() || text == "•" || text == "&" || text == "," {
                        continue;
                    }
                    match extract_browse_target(run.get("navigationEndpoint")) {
                        Some(BrowseTarget::Artist { browse_id }) => artists.push(ArtistRef {
                            id: Some(browse_id),
                            name: text.to_owned(),
                        }),
                        Some(BrowseTarget::Album { browse_id }) if album.is_none() => {
                            album = Some(AlbumRef {
                                id: Some(browse_id),
                                title: text.to_owned(),
                            });
                        }
                        _ => {}
                    }
                }
            }
            if artists.is_empty()
                && let Some(short) = join_runs(item.get("shortBylineText"))
            {
                artists.push(ArtistRef {
                    id: None,
                    name: short,
                });
            }
            let duration = join_runs(item.get("lengthText")).and_then(|s| parse_duration_str(&s));
            let thumbnails = extract_thumbnails(item.pointer("/thumbnail/thumbnails"));
            let is_explicit = is_explicit_badges(item.get("badges"));
            Some(Track {
                video_id: video_id.to_owned(),
                title,
                artists,
                album,
                duration,
                thumbnails,
                is_explicit,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{parse_browse_page, parse_watch_playlist_tracks};
    use pm_core::{BrowseItem, BrowseTarget, ShelfLayout};
    use serde_json::json;

    #[test]
    fn parses_home_shelves_verbatim_order_strapline_and_continuation() {
        let raw = json!({
            "background": {
                "musicThumbnailRenderer": {
                    "thumbnail": { "thumbnails": [{ "url": "https://lh3.googleusercontent.com/bg", "width": 1200, "height": 600 }] }
                }
            },
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "header": {
                                        "chipCloudRenderer": {
                                            "chips": [{
                                                "chipCloudChipRenderer": {
                                                    "text": { "runs": [{ "text": "Focus" }] },
                                                    "isSelected": false,
                                                    "navigationEndpoint": {
                                                        "browseEndpoint": { "params": "ggMPOg1uX1JOQWZFeDByc2Jm" }
                                                    }
                                                }
                                            }]
                                        }
                                    },
                                    "contents": [
                                        {
                                            "musicCarouselShelfRenderer": {
                                                "numItemsPerColumn": "4",
                                                "header": {
                                                    "musicCarouselShelfBasicHeaderRenderer": {
                                                        "strapline": { "runs": [{ "text": "START RADIO FROM A SONG" }] },
                                                        "title": { "runs": [{ "text": "Quick picks" }] },
                                                        "moreContentButton": {
                                                            "buttonRenderer": {
                                                                "text": { "runs": [{ "text": "Play all" }] },
                                                                "navigationEndpoint": {
                                                                    "watchPlaylistEndpoint": { "playlistId": "RDAMVM123" }
                                                                }
                                                            }
                                                        }
                                                    }
                                                },
                                                "contents": [{
                                                    "musicResponsiveListItemRenderer": {
                                                        "playlistItemData": { "videoId": "xm4xk-GE6rY" },
                                                        "flexColumns": [
                                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "KATAMARI" }] } } },
                                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                                                                { "text": "femtanyl", "navigationEndpoint": { "browseEndpoint": { "browseId": "UCj5c28ez9-QD0ard5b0dgtQ" } } },
                                                                { "text": " • " },
                                                                { "text": "18M plays" }
                                                            ] } } }
                                                        ]
                                                    }
                                                }]
                                            }
                                        },
                                        {
                                            "musicCarouselShelfRenderer": {
                                                "header": {
                                                    "musicCarouselShelfBasicHeaderRenderer": {
                                                        "title": { "runs": [{ "text": "Mixed shelf" }] }
                                                    }
                                                },
                                                "contents": [
                                                    {
                                                        "musicTwoRowItemRenderer": {
                                                            "title": { "runs": [{ "text": "Top Playlist" }] },
                                                            "subtitle": { "runs": [{ "text": "Chart • YouTube Music" }] },
                                                            "navigationEndpoint": { "browseEndpoint": { "browseId": "RDCLAK5uy_abc" } }
                                                        }
                                                    },
                                                    {
                                                        "musicTwoRowItemRenderer": {
                                                            "title": { "runs": [{ "text": "Great Album" }] },
                                                            "subtitle": { "runs": [{ "text": "Album • Artist • 2025" }] },
                                                            "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_xyz" } }
                                                        }
                                                    }
                                                ]
                                            }
                                        }
                                    ],
                                    "continuations": [{
                                        "nextContinuationData": { "continuation": "TOKEN_PAGE_2" }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        });

        let page = parse_browse_page("FEmusic_home", &raw);
        assert_eq!(page.chips.len(), 1);
        assert_eq!(page.chips[0].label, "Focus");
        assert_eq!(page.continuation.as_deref(), Some("TOKEN_PAGE_2"));
        assert_eq!(page.background_url.as_deref(), Some("https://lh3.googleusercontent.com/bg"));
        assert_eq!(page.shelves.len(), 2);

        let s0 = &page.shelves[0];
        assert_eq!(s0.title.as_deref(), Some("Quick picks"));
        assert_eq!(s0.strapline.as_deref(), Some("START RADIO FROM A SONG"));
        assert_eq!(s0.layout, ShelfLayout::TrackColumns { rows_per_column: 4 });
        assert_eq!(s0.action.as_ref().map(|a| a.label.as_str()), Some("Play all"));
        match &s0.items[0] {
            BrowseItem::Track { track, subtitle, .. } => {
                assert_eq!(track.video_id, "xm4xk-GE6rY");
                assert_eq!(track.artists[0].name, "femtanyl");
                assert_eq!(subtitle, "femtanyl • 18M plays");
            }
            other => panic!("expected Track, got {other:?}"),
        }

        // Interleaved playlist then album order is preserved exactly.
        let s1 = &page.shelves[1];
        assert!(matches!(
            &s1.items[0],
            BrowseItem::Card { target: BrowseTarget::Playlist { .. }, .. }
        ));
        assert!(matches!(
            &s1.items[1],
            BrowseItem::Card { target: BrowseTarget::Album { .. }, .. }
        ));
    }

    #[test]
    fn parses_explore_nav_buttons_and_continuations() {
        let explore_raw = json!({
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "gridRenderer": {
                                            "header": { "gridHeaderRenderer": { "title": { "runs": [{ "text": "Moods & genres" }] } } },
                                            "items": [{
                                                "musicNavigationButtonRenderer": {
                                                    "buttonText": { "runs": [{ "text": "Chill" }] },
                                                    "solid": { "leftStripeColor": 4281576360u64 },
                                                    "clickCommand": {
                                                        "browseEndpoint": {
                                                            "browseId": "FEmusic_moods_and_genres_category",
                                                            "params": "ggMPOg1uX1pE"
                                                        }
                                                    },
                                                    "iconStyle": { "icon": { "iconType": "MUSIC_SHUFFLE" } }
                                                }
                                            }]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        });
        let page = parse_browse_page("FEmusic_explore", &explore_raw);
        assert_eq!(page.shelves.len(), 1);
        assert_eq!(page.shelves[0].layout, ShelfLayout::NavigationGrid);
        match &page.shelves[0].items[0] {
            BrowseItem::NavButton { label, accent_rgb, browse_id, params, .. } => {
                assert_eq!(label, "Chill");
                assert_eq!(*accent_rgb, 4281576360u32 & 0x00FF_FFFF);
                assert_eq!(browse_id, "FEmusic_moods_and_genres_category");
                assert_eq!(params.as_deref(), Some("ggMPOg1uX1pE"));
            }
            other => panic!("expected NavButton, got {other:?}"),
        }

        let cont_raw = json!({
            "continuationContents": {
                "sectionListContinuation": {
                    "contents": [{
                        "musicShelfRenderer": {
                            "title": { "runs": [{ "text": "Trending" }] },
                            "contents": [{
                                "musicResponsiveListItemRenderer": {
                                    "playlistItemData": { "videoId": "coT-TN5U1V8" },
                                    "flexColumns": [
                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "still love you (Slowed)" }] } } },
                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "GLM-RST" }] } } }
                                    ]
                                }
                            }]
                        }
                    }],
                    "continuations": [{ "nextContinuationData": { "continuation": "TOKEN_PAGE_3" } }]
                }
            }
        });
        let cont = parse_browse_page("FEmusic_home", &cont_raw);
        assert_eq!(cont.shelves.len(), 1);
        assert_eq!(cont.shelves[0].title.as_deref(), Some("Trending"));
        assert_eq!(cont.continuation.as_deref(), Some("TOKEN_PAGE_3"));
    }

    #[test]
    fn parses_watch_playlist_tracks() {
        let raw = json!({
            "contents": {
                "singleColumnMusicWatchNextResultsRenderer": {
                    "tabbedRenderer": {
                        "watchNextTabbedResultsRenderer": {
                            "tabs": [{
                                "tabRenderer": {
                                    "content": {
                                        "musicQueueRenderer": {
                                            "content": {
                                                "playlistPanelRenderer": {
                                                    "contents": [{
                                                        "playlistPanelVideoRenderer": {
                                                            "videoId": "xm4xk-GE6rY",
                                                            "title": { "runs": [{ "text": "KATAMARI" }] },
                                                            "shortBylineText": { "runs": [{ "text": "femtanyl" }] },
                                                            "lengthText": { "runs": [{ "text": "2:38" }] }
                                                        }
                                                    }]
                                                }
                                            }
                                        }
                                    }
                                }
                            }]
                        }
                    }
                }
            }
        });
        let tracks = parse_watch_playlist_tracks(&raw);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].video_id, "xm4xk-GE6rY");
        assert_eq!(tracks[0].title, "KATAMARI");
        assert_eq!(tracks[0].artists[0].name, "femtanyl");
    }
}
