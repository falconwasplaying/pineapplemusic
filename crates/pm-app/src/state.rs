//! Navigation state, detail pages, EQ presets, and async backend messages for `pm-app`.

use std::path::PathBuf;
use std::sync::Arc;

use crate::icons::MaterialIcon;
use gpui::RenderImage;
use pm_core::{BrowsePage, SearchResults, Track};
use pm_ytm::{
    AlbumDetail, ArtistDetail, DeviceAndUserCode, OAuth2ClientID, OAuth2Tokens, PendingStreamBody,
    PlaylistDetail, YtmClient,
};

/// Primary sidebar navigation tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTab {
    Home,
    Explore,
    Library,
    Search,
    Queue,
    Lyrics,
    Downloads,
    Equalizer,
    Plugins,
}

/// Active tab inside the YouTube Music-style Watch / Now Playing split panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchTab {
    UpNext,
    Lyrics,
}

impl NavTab {
    pub const PRIMARY: [Self; 3] = [Self::Home, Self::Explore, Self::Library];
    pub const OVERFLOW_MENU: [Self; 5] = [
        Self::Queue,
        Self::Lyrics,
        Self::Downloads,
        Self::Equalizer,
        Self::Plugins,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Explore => "Explore",
            Self::Library => "Library",
            Self::Search => "Search",
            Self::Queue => "Playback Queue",
            Self::Lyrics => "Lyrics",
            Self::Downloads => "Offline Downloads",
            Self::Equalizer => "Equalizer & DSP",
            Self::Plugins => "Settings & Plugins",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Explore => "Explore",
            Self::Library => "Library",
            Self::Search => "Search",
            Self::Queue => "Queue",
            Self::Lyrics => "Lyrics",
            Self::Downloads => "Offline",
            Self::Equalizer => "EQ",
            Self::Plugins => "Settings",
        }
    }

    pub fn id_key(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Explore => "explore",
            Self::Library => "library",
            Self::Search => "search",
            Self::Queue => "queue",
            Self::Lyrics => "lyrics",
            Self::Downloads => "downloads",
            Self::Equalizer => "equalizer",
            Self::Plugins => "plugins",
        }
    }

    pub fn icon(self, active: bool) -> MaterialIcon {
        match (self, active) {
            (Self::Home, true) => MaterialIcon::HomeFilled,
            (Self::Home, false) => MaterialIcon::Home,
            (Self::Explore, true) => MaterialIcon::ExploreFilled,
            (Self::Explore, false) => MaterialIcon::Explore,
            (Self::Library, _) => MaterialIcon::LibraryMusic,
            (Self::Search, _) => MaterialIcon::Search,
            (Self::Queue, _) => MaterialIcon::Queue,
            (Self::Lyrics, true) => MaterialIcon::LyricsFilled,
            (Self::Lyrics, false) => MaterialIcon::Lyrics,
            (Self::Downloads, _) => MaterialIcon::Download,
            (Self::Equalizer, _) => MaterialIcon::Equalizer,
            (Self::Plugins, true) => MaterialIcon::Settings,
            (Self::Plugins, false) => MaterialIcon::Settings,
        }
    }
}

/// Optional drill-down detail page pushed over browse/search views.
#[derive(Debug, Clone)]
pub enum DetailPage {
    Album(AlbumDetail),
    Artist(ArtistDetail),
    Playlist(PlaylistDetail),
    Browse(BrowsePage),
}

/// Curated 10-band equalizer presets (`31 Hz .. 16 kHz`).
#[derive(Debug, Clone, Copy)]
pub struct EqPreset {
    pub name: &'static str,
    pub gains_db: [f32; 10],
}

pub const EQ_PRESETS: &[EqPreset] = &[
    EqPreset {
        name: "Flat",
        gains_db: [0.0; 10],
    },
    EqPreset {
        name: "Bass Boost",
        gains_db: [6.0, 5.0, 3.5, 1.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    },
    EqPreset {
        name: "Vocal",
        gains_db: [-2.0, -1.5, 0.0, 2.0, 4.0, 4.5, 3.0, 1.0, 0.0, -1.0],
    },
    EqPreset {
        name: "Rock",
        gains_db: [4.0, 3.0, 1.5, -1.0, -1.5, 0.5, 2.5, 3.5, 4.0, 3.5],
    },
    EqPreset {
        name: "Electronic",
        gains_db: [5.5, 4.5, 2.0, -1.0, -1.5, 0.5, 2.0, 3.5, 4.5, 5.0],
    },
];

/// Messages sent from Tokio background tasks back to the GPUI view loop.
pub enum BackendMsg {
    YtmReady(Result<YtmClient, String>),
    HomePageLoaded {
        page: Result<BrowsePage, String>,
        append: bool,
    },
    ExplorePageLoaded(Result<BrowsePage, String>),
    WatchPlaylistLoaded(Result<Vec<Track>, String>),
    SearchLoaded(Result<SearchResults, String>),
    DetailLoaded(Result<DetailPage, String>),
    BlurredBackgroundReady {
        url: String,
        image: Arc<RenderImage>,
    },
    RadioLoaded(Result<Vec<Track>, String>),
    StreamReady {
        video_id: String,
        url: String,
        user_agent: String,
        mime_type: String,
        content_length: Option<u64>,
        duration: Option<std::time::Duration>,
        initial_bytes: Vec<u8>,
        live_response: Option<PendingStreamBody>,
    },
    StreamInnerTubeFailed {
        video_id: String,
        error: String,
    },
    StreamFailed {
        video_id: String,
        error: String,
    },
    DownloadFinished {
        title: String,
        result: Result<PathBuf, String>,
    },
    OAuthCodeReady(Result<(OAuth2ClientID, DeviceAndUserCode), String>),
    OAuthSignedIn(Result<OAuth2Tokens, String>),
}
