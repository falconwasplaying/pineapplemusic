//! Shared music, playback, queue, and search domain models.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Reference to an artist attached to a track or album.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistRef {
    pub id: Option<String>,
    pub name: String,
}

/// Reference to an album attached to a track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumRef {
    pub id: Option<String>,
    pub title: String,
}

/// Remote artwork thumbnail descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thumbnail {
    pub url: String,
    pub width: u32,
    pub height: u32,
}

/// Playable YouTube Music track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub video_id: String,
    pub title: String,
    pub artists: Vec<ArtistRef>,
    pub album: Option<AlbumRef>,
    pub duration: Option<Duration>,
    pub thumbnails: Vec<Thumbnail>,
    pub is_explicit: bool,
}

impl Track {
    /// Returns a comma-separated artist display string, or `"Unknown Artist"` when empty.
    pub fn artists_display(&self) -> String {
        if self.artists.is_empty() {
            return "Unknown Artist".to_owned();
        }
        self.artists
            .iter()
            .map(|artist| artist.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Returns the largest available artwork thumbnail, if any.
    pub fn best_thumbnail(&self) -> Option<&Thumbnail> {
        self.thumbnails
            .iter()
            .max_by_key(|thumb| thumb.width.saturating_mul(thumb.height))
    }

    /// Returns the track duration formatted as `M:SS` or `H:MM:SS`.
    pub fn duration_display(&self) -> String {
        match self.duration {
            Some(dur) => format_duration(dur),
            None => "--:--".to_owned(),
        }
    }
}

/// Formats a [`Duration`] into `M:SS` or `H:MM:SS`.
pub fn format_duration(duration: Duration) -> String {
    let total_secs = duration.as_secs();
    let hours = total_secs / 3600;
    let minutes = (total_secs % 3600) / 60;
    let seconds = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Summary card for an album in search, artist, or explore views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumSummary {
    pub browse_id: String,
    pub title: String,
    pub artist: Option<String>,
    pub year: Option<String>,
    pub thumbnails: Vec<Thumbnail>,
    pub is_explicit: bool,
}

/// Summary card for an artist in search or explore views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistSummary {
    pub browse_id: String,
    pub name: String,
    pub subscribers: Option<String>,
    pub thumbnails: Vec<Thumbnail>,
}

/// Summary card for a playlist in search or explore views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistSummary {
    pub browse_id: String,
    pub title: String,
    pub author: Option<String>,
    pub track_count: Option<String>,
    pub thumbnails: Vec<Thumbnail>,
}

/// Grouped search results returned by YouTube Music.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResults {
    pub query: String,
    pub songs: Vec<Track>,
    #[serde(default)]
    pub videos: Vec<Track>,
    pub albums: Vec<AlbumSummary>,
    pub artists: Vec<ArtistSummary>,
    pub playlists: Vec<PlaylistSummary>,
}

/// Section of items on the Home or Explore feed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeSection {
    pub title: String,
    pub tracks: Vec<Track>,
    pub albums: Vec<AlbumSummary>,
    pub playlists: Vec<PlaylistSummary>,
}

/// Mood or category chip returned by YouTube Music Home (`chipCloudRenderer`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeChip {
    pub label: String,
    pub params: Option<String>,
    pub is_selected: bool,
}

/// Structured Home browse payload including shelves, mood chips, and InnerTube ambient background URL.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeFeed {
    pub sections: Vec<HomeSection>,
    pub chips: Vec<HomeChip>,
    pub background_url: Option<String>,
}

/// Target destination attached to an item or shelf action button on a YouTube Music browse page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BrowseTarget {
    Video {
        video_id: String,
        playlist_id: Option<String>,
    },
    Album {
        browse_id: String,
    },
    Artist {
        browse_id: String,
    },
    Playlist {
        browse_id: String,
    },
    Page {
        browse_id: String,
        params: Option<String>,
    },
    WatchPlaylist {
        playlist_id: String,
        params: Option<String>,
    },
}

/// Header action button returned by YouTube Music (e.g. `"More"` or `"Play all"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowseAction {
    pub label: String,
    pub target: BrowseTarget,
}

/// Shelf layout matching the raw YouTube Music renderer type.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShelfLayout {
    #[default]
    Carousel,
    SpeedDial {
        rows_per_page: usize,
    },
    TrackColumns {
        rows_per_column: usize,
    },
    List,
    NavigationGrid,
    CardGrid,
}

/// Lossless item inside a [`BrowseShelf`], preserving exact server titles, subtitles, and order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BrowseItem {
    Track {
        track: Track,
        subtitle: String,
        is_video: bool,
        playlist_id: Option<String>,
    },
    Card {
        title: String,
        subtitle: String,
        target: BrowseTarget,
        thumbnails: Vec<Thumbnail>,
        is_artist: bool,
        is_video: bool,
        #[serde(default)]
        is_explicit: bool,
        #[serde(default)]
        show_chevron: bool,
    },
    NavButton {
        label: String,
        accent_rgb: u32,
        browse_id: String,
        params: Option<String>,
        icon_type: Option<String>,
    },
}

/// Exact shelf returned by YouTube Music `WEB_REMIX` `/browse`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowseShelf {
    pub title: Option<String>,
    pub strapline: Option<String>,
    #[serde(default)]
    pub strapline_thumbnail: Option<String>,
    pub layout: ShelfLayout,
    pub items: Vec<BrowseItem>,
    pub action: Option<BrowseAction>,
}

/// Exact ordered browse page returned by YouTube Music (`FEmusic_home`, `FEmusic_explore`, charts,
/// new releases, moods & genres, and shelf `"More"` pages).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowsePage {
    pub browse_id: String,
    pub title: Option<String>,
    pub chips: Vec<HomeChip>,
    pub background_url: Option<String>,
    pub shelves: Vec<BrowseShelf>,
    pub continuation: Option<String>,
}

/// Single line of timed or plain lyrics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    pub start: Duration,
    pub end: Option<Duration>,
    pub text: String,
}

/// Lyrics payload for a track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    pub plain: Option<String>,
    pub source: String,
    pub is_synced: bool,
}

impl Lyrics {
    /// Finds the active synced lyric index at `position`.
    pub fn active_line_at(&self, position: Duration) -> Option<usize> {
        if !self.is_synced || self.lines.is_empty() {
            return None;
        }
        let idx = self.lines.partition_point(|line| line.start <= position);
        idx.checked_sub(1)
    }
}

/// Playback repeat mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    /// Cycles through `Off -> All -> One -> Off`.
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

/// Current state of the audio playback pipeline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackStatus {
    #[default]
    Stopped,
    Loading,
    Playing,
    Paused,
}

/// Read-only snapshot of live playback state for the UI and plugins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaybackSnapshot {
    pub track: Option<Track>,
    pub status: PlaybackStatus,
    pub position: Duration,
    pub duration: Option<Duration>,
    pub volume: f32,
    pub muted: bool,
    pub repeat: RepeatMode,
    pub shuffle: bool,
    /// Normalized 16-band energy levels in `[0.0, 1.0]` for lightweight visualizers.
    pub spectrum: [f32; 16],
}

impl Default for PlaybackSnapshot {
    fn default() -> Self {
        Self {
            track: None,
            status: PlaybackStatus::Stopped,
            position: Duration::ZERO,
            duration: None,
            volume: 0.85,
            muted: false,
            repeat: RepeatMode::Off,
            shuffle: false,
            spectrum: [0.0; 16],
        }
    }
}

/// Ordered playback queue with deterministic cursor, repeat, and shuffle navigation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueState {
    tracks: Vec<Track>,
    current_index: Option<usize>,
    repeat: RepeatMode,
    shuffle: bool,
}

impl QueueState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current_index
    }

    pub fn current_track(&self) -> Option<&Track> {
        self.current_index.and_then(|idx| self.tracks.get(idx))
    }

    pub fn repeat(&self) -> RepeatMode {
        self.repeat
    }

    pub fn set_repeat(&mut self, repeat: RepeatMode) {
        self.repeat = repeat;
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    pub fn set_shuffle(&mut self, shuffle: bool) {
        self.shuffle = shuffle;
    }

    /// Replaces the queue with `tracks` and starts at `start_index` if valid.
    pub fn replace_all(&mut self, tracks: Vec<Track>, start_index: usize) -> Option<&Track> {
        self.tracks = tracks;
        self.current_index = if start_index < self.tracks.len() {
            Some(start_index)
        } else if self.tracks.is_empty() {
            None
        } else {
            Some(0)
        };
        self.current_track()
    }

    /// Inserts `track` right after the current item (or at index 0 if empty) and selects it.
    pub fn play_now(&mut self, track: Track) -> &Track {
        let insert_at = match self.current_index {
            Some(idx) if idx + 1 <= self.tracks.len() => idx + 1,
            _ => self.tracks.len(),
        };
        self.tracks.insert(insert_at, track);
        self.current_index = Some(insert_at);
        &self.tracks[insert_at]
    }

    /// Appends `track` to the end of the queue without changing the active item unless empty.
    pub fn enqueue(&mut self, track: Track) {
        self.tracks.push(track);
        if self.current_index.is_none() {
            self.current_index = Some(0);
        }
    }

    /// Selects a specific queue index if in bounds.
    pub fn jump_to(&mut self, index: usize) -> Option<&Track> {
        if index < self.tracks.len() {
            self.current_index = Some(index);
            self.current_track()
        } else {
            None
        }
    }

    /// Advances to the next track respecting repeat and optional pseudo-random shuffle.
    pub fn advance(&mut self, shuffle_seed: u64) -> Option<&Track> {
        let len = self.tracks.len();
        if len == 0 {
            self.current_index = None;
            return None;
        }
        let current = self.current_index.unwrap_or(0);
        if self.repeat == RepeatMode::One {
            self.current_index = Some(current);
            return self.current_track();
        }
        if self.shuffle && len > 1 {
            // Deterministic step from caller-supplied entropy avoids an RNG dependency in pm-core.
            let step = (shuffle_seed as usize % (len - 1)) + 1;
            self.current_index = Some((current + step) % len);
            return self.current_track();
        }
        if current + 1 < len {
            self.current_index = Some(current + 1);
            self.current_track()
        } else if self.repeat == RepeatMode::All {
            self.current_index = Some(0);
            self.current_track()
        } else {
            None
        }
    }

    /// Moves to the previous track in the queue.
    pub fn previous(&mut self) -> Option<&Track> {
        let len = self.tracks.len();
        if len == 0 {
            self.current_index = None;
            return None;
        }
        let current = self.current_index.unwrap_or(0);
        if current > 0 {
            self.current_index = Some(current - 1);
        } else if self.repeat == RepeatMode::All {
            self.current_index = Some(len - 1);
        } else {
            self.current_index = Some(0);
        }
        self.current_track()
    }

    /// Removes the item at `index`, keeping `current_index` consistent.
    pub fn remove(&mut self, index: usize) -> Option<Track> {
        if index >= self.tracks.len() {
            return None;
        }
        let removed = self.tracks.remove(index);
        self.current_index = match self.current_index {
            Some(_) if self.tracks.is_empty() => None,
            Some(cur) if index < cur => Some(cur - 1),
            Some(cur) if index == cur => Some(cur.min(self.tracks.len() - 1)),
            other => other,
        };
        Some(removed)
    }

    /// Clears the entire queue.
    pub fn clear(&mut self) {
        self.tracks.clear();
        self.current_index = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_track(id: &str) -> Track {
        Track {
            video_id: id.to_owned(),
            title: format!("Song {id}"),
            artists: vec![ArtistRef {
                id: None,
                name: "Artist".to_owned(),
            }],
            album: None,
            duration: Some(Duration::from_secs(185)),
            thumbnails: vec![
                Thumbnail {
                    url: "https://example.com/small.jpg".to_owned(),
                    width: 120,
                    height: 120,
                },
                Thumbnail {
                    url: "https://example.com/large.jpg".to_owned(),
                    width: 544,
                    height: 544,
                },
            ],
            is_explicit: false,
        }
    }

    #[test]
    fn queue_advances_and_respects_repeat_modes() {
        let mut queue = QueueState::new();
        queue.replace_all(
            vec![sample_track("a"), sample_track("b"), sample_track("c")],
            0,
        );

        assert_eq!(queue.current_track().map(|t| t.video_id.as_str()), Some("a"));
        assert_eq!(queue.advance(0).map(|t| t.video_id.as_str()), Some("b"));
        assert_eq!(queue.advance(0).map(|t| t.video_id.as_str()), Some("c"));
        assert_eq!(queue.advance(0), None);

        queue.set_repeat(RepeatMode::All);
        assert_eq!(queue.advance(0).map(|t| t.video_id.as_str()), Some("a"));

        queue.set_repeat(RepeatMode::One);
        assert_eq!(queue.advance(0).map(|t| t.video_id.as_str()), Some("a"));
    }

    #[test]
    fn queue_shuffle_never_stays_on_same_track_when_multiple_exist() {
        let mut queue = QueueState::new();
        queue.replace_all(vec![sample_track("a"), sample_track("b")], 0);
        queue.set_shuffle(true);
        for seed in 0..10 {
            let prev = queue.current_index().unwrap();
            let next = queue.advance(seed).unwrap();
            assert_ne!(next.video_id, if prev == 0 { "a" } else { "b" });
        }
    }

    #[test]
    fn queue_remove_adjusts_cursor_correctly() {
        let mut queue = QueueState::new();
        queue.replace_all(
            vec![sample_track("a"), sample_track("b"), sample_track("c")],
            2,
        );
        queue.remove(0);
        assert_eq!(queue.current_index(), Some(1));
        assert_eq!(queue.current_track().map(|t| t.video_id.as_str()), Some("c"));

        queue.remove(1);
        assert_eq!(queue.current_index(), Some(0));
        assert_eq!(queue.current_track().map(|t| t.video_id.as_str()), Some("b"));
    }

    #[test]
    fn lyrics_lookup_finds_latest_active_line() {
        let lyrics = Lyrics {
            is_synced: true,
            source: "lrclib".to_owned(),
            plain: None,
            lines: vec![
                LyricLine {
                    start: Duration::from_secs(5),
                    end: None,
                    text: "Line 1".to_owned(),
                },
                LyricLine {
                    start: Duration::from_secs(12),
                    end: None,
                    text: "Line 2".to_owned(),
                },
            ],
        };

        assert_eq!(lyrics.active_line_at(Duration::from_secs(2)), None);
        assert_eq!(lyrics.active_line_at(Duration::from_secs(5)), Some(0));
        assert_eq!(lyrics.active_line_at(Duration::from_secs(11)), Some(0));
        assert_eq!(lyrics.active_line_at(Duration::from_secs(15)), Some(1));
    }

    #[test]
    fn track_helpers_pick_largest_thumbnail_and_format_duration() {
        let track = sample_track("x");
        assert_eq!(
            track.best_thumbnail().map(|t| t.url.as_str()),
            Some("https://example.com/large.jpg")
        );
        assert_eq!(track.duration_display(), "3:05");
        assert_eq!(format_duration(Duration::from_secs(3661)), "1:01:01");
    }
}
