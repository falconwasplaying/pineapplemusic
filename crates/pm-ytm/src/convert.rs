//! Conversions from `innertube-rs` responses into `pm-core` domain models.

use std::time::Duration;

use innertube_rs::{
    MusicAlbumItem, MusicArtistItem, MusicArtistRef, MusicHomeFeed, MusicLyrics,
    MusicPlaylistItem, MusicSearchResults, MusicTrackItem, StreamingFormat,
};
use pm_core::{
    AlbumRef, AlbumSummary, ArtistRef, ArtistSummary, HomeSection, Lyrics, PlaylistSummary,
    SearchResults, Thumbnail, Track,
};

/// Parses a `M:SS` or `H:MM:SS` duration string into a [`Duration`].
pub fn parse_duration_str(raw: &str) -> Option<Duration> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parts: Vec<u64> = trimmed
        .split(':')
        .map(|segment| segment.trim().parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;

    let secs = match parts.as_slice() {
        [m, s] => m.checked_mul(60)?.checked_add(*s)?,
        [h, m, s] => h
            .checked_mul(3600)?
            .checked_add(m.checked_mul(60)?)?
            .checked_add(*s)?,
        _ => return None,
    };
    Some(Duration::from_secs(secs))
}

pub fn thumbnail_from_url(url: Option<String>) -> Vec<Thumbnail> {
    url.filter(|u| !u.is_empty())
        .map(|url| {
            vec![Thumbnail {
                url,
                width: 544,
                height: 544,
            }]
        })
        .unwrap_or_default()
}

pub fn artist_ref_from_ytm(artist: MusicArtistRef) -> ArtistRef {
    ArtistRef {
        id: artist.browse_id,
        name: artist.name,
    }
}

pub fn track_from_ytm(item: MusicTrackItem) -> Track {
    let duration = item
        .duration_ms
        .map(Duration::from_millis)
        .or_else(|| item.duration.as_deref().and_then(parse_duration_str));

    Track {
        video_id: item.video_id,
        title: item.title,
        artists: item.artists.into_iter().map(artist_ref_from_ytm).collect(),
        album: item.album.map(|album| AlbumRef {
            id: album.browse_id,
            title: album.title,
        }),
        duration,
        thumbnails: thumbnail_from_url(item.thumbnail),
        is_explicit: item.is_explicit,
    }
}

pub fn album_from_ytm(item: MusicAlbumItem) -> AlbumSummary {
    let artist = item.artist.or_else(|| {
        if item.artists.is_empty() {
            None
        } else {
            Some(
                item.artists
                    .iter()
                    .map(|a| a.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        }
    });

    AlbumSummary {
        browse_id: item.browse_id,
        title: item.title,
        artist,
        year: item.year,
        thumbnails: thumbnail_from_url(item.thumbnail),
        is_explicit: false,
    }
}

pub fn artist_from_ytm(item: MusicArtistItem) -> ArtistSummary {
    ArtistSummary {
        browse_id: item.browse_id,
        name: item.name,
        subscribers: item.subscribers,
        thumbnails: thumbnail_from_url(item.thumbnail),
    }
}

pub fn playlist_from_ytm(item: MusicPlaylistItem) -> PlaylistSummary {
    PlaylistSummary {
        browse_id: item.browse_id,
        title: item.title,
        author: item.author,
        track_count: item.track_count.map(|c| format!("{c} tracks")),
        thumbnails: thumbnail_from_url(item.thumbnail),
    }
}

/// Returns true if `id` looks like a YouTube watch video ID rather than a channel/album/playlist browse ID.
pub fn is_playable_video_id(id: &str) -> bool {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.len() >= 24 || trimmed.chars().any(char::is_whitespace) {
        return false;
    }
    const NON_VIDEO_PREFIXES: &[&str] = &[
        "UC",
        "MPRE",
        "VL",
        "PL",
        "OLAK",
        "FE",
        "SP",
        "MPLA",
        "ytchannel:",
    ];
    !NON_VIDEO_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
}

pub fn search_results_from_ytm(query: &str, raw: MusicSearchResults) -> SearchResults {
    let songs: Vec<Track> = raw
        .songs
        .into_iter()
        .map(track_from_ytm)
        .filter(|t| is_playable_video_id(&t.video_id))
        .collect();
    let videos: Vec<Track> = raw
        .videos
        .into_iter()
        .map(track_from_ytm)
        .filter(|t| is_playable_video_id(&t.video_id))
        .collect();

    SearchResults {
        query: query.to_owned(),
        songs,
        videos,
        albums: raw.albums.into_iter().map(album_from_ytm).collect(),
        artists: raw.artists.into_iter().map(artist_from_ytm).collect(),
        playlists: raw.playlists.into_iter().map(playlist_from_ytm).collect(),
    }
}

pub fn home_sections_from_ytm(feed: MusicHomeFeed) -> Vec<HomeSection> {
    feed.shelves
        .into_iter()
        .map(|shelf| HomeSection {
            title: shelf.title,
            tracks: shelf.tracks.into_iter().map(track_from_ytm).collect(),
            albums: shelf.albums.into_iter().map(album_from_ytm).collect(),
            playlists: shelf.playlists.into_iter().map(playlist_from_ytm).collect(),
        })
        .collect()
}

pub fn lyrics_from_ytm(raw: MusicLyrics) -> Option<Lyrics> {
    let trimmed = raw.lyrics_text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(Lyrics {
        lines: Vec::new(),
        plain: Some(trimmed.to_owned()),
        source: raw
            .footer
            .unwrap_or_else(|| "YouTube Music".to_owned()),
        is_synced: false,
    })
}

pub fn parse_format_duration(fmt: &StreamingFormat) -> Option<Duration> {
    fmt.approx_duration_ms
        .as_deref()
        .and_then(|ms| ms.parse::<u64>().ok())
        .map(Duration::from_millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mm_ss_and_hh_mm_ss_durations() {
        assert_eq!(parse_duration_str("3:45"), Some(Duration::from_secs(225)));
        assert_eq!(
            parse_duration_str("1:02:03"),
            Some(Duration::from_secs(3723))
        );
        assert_eq!(parse_duration_str(""), None);
        assert_eq!(parse_duration_str("invalid"), None);
    }

    #[test]
    fn converts_music_track_item_preserving_artists_and_duration() {
        let item = MusicTrackItem {
            video_id: "abc123".to_owned(),
            title: "Night Dancer".to_owned(),
            artists: vec![MusicArtistRef {
                name: "imase".to_owned(),
                browse_id: Some("UC123".to_owned()),
            }],
            album: Some(innertube_rs::MusicAlbumRef {
                title: "BONSAI".to_owned(),
                browse_id: Some("MPRE1".to_owned()),
            }),
            duration: Some("3:30".to_owned()),
            duration_ms: None,
            thumbnail: Some("https://img.example/cover.jpg".to_owned()),
            is_explicit: true,
            like_status: Default::default(),
        };

        let track = track_from_ytm(item);
        assert_eq!(track.video_id, "abc123");
        assert_eq!(track.artists_display(), "imase");
        assert_eq!(track.duration, Some(Duration::from_secs(210)));
        assert!(track.is_explicit);
        assert_eq!(
            track.best_thumbnail().map(|t| t.url.as_str()),
            Some("https://img.example/cover.jpg")
        );
    }

    #[test]
    fn ignores_empty_ytm_lyrics() {
        let empty = MusicLyrics {
            lyrics_text: "   \n ".to_owned(),
            footer: None,
            title: None,
            is_synced: false,
        };
        assert!(lyrics_from_ytm(empty).is_none());
    }

    #[test]
    fn filters_non_video_browse_ids_from_search_tracks() {
        assert!(is_playable_video_id("xm4xk-GE6rY"));
        assert!(is_playable_video_id("abc123"));
        assert!(!is_playable_video_id(""));
        assert!(!is_playable_video_id("UCj5c28ez9-QD0ard5b0dgtQ"));
        assert!(!is_playable_video_id("MPREb_12345"));
        assert!(!is_playable_video_id("VLPL_12345"));

        let raw = MusicSearchResults {
            songs: vec![
                MusicTrackItem {
                    video_id: "UCj5c28ez9-QD0ard5b0dgtQ".to_owned(),
                    title: "femtanyl".to_owned(),
                    ..Default::default()
                },
                MusicTrackItem {
                    video_id: "xm4xk-GE6rY".to_owned(),
                    title: "KATAMARI".to_owned(),
                    ..Default::default()
                },
            ],
            videos: vec![MusicTrackItem {
                video_id: "zF_7jF696jo".to_owned(),
                title: "GIRL HELL 1999".to_owned(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let converted = search_results_from_ytm("femtanyl", raw);
        assert_eq!(converted.songs.len(), 1);
        assert_eq!(converted.songs[0].video_id, "xm4xk-GE6rY");
        assert_eq!(converted.videos.len(), 1);
        assert_eq!(converted.videos[0].video_id, "zF_7jF696jo");
    }
}
