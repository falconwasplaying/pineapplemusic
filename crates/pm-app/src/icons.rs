//! Material 3 (Google Material Symbols) SVG icon catalog and GPUI `AssetSource`.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{AssetSource, Rgba, SharedString, Styled, Svg, px, svg};
use md_icons::rounded;

/// Material 3 icon identifiers used throughout `pineapplemusic`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialIcon {
    Home,
    HomeFilled,
    Explore,
    ExploreFilled,
    Search,
    Queue,
    Lyrics,
    LyricsFilled,
    Download,
    Equalizer,
    Plugins,
    PluginsFilled,
    Play,
    Pause,
    SkipPrev,
    SkipNext,
    Shuffle,
    Repeat,
    RepeatOne,
    VolumeUp,
    VolumeOff,
    Refresh,
    Palette,
    MiniPlayer,
    Expand,
    Back,
    Add,
    Delete,
    MusicNote,
    Radio,
    Check,
    Key,
    Save,
    Tune,
    Menu,
    ChevronLeft,
    ChevronRight,
    ArrowDropUp,
    ArrowDropDown,
    Close,
    NewReleases,
    TrendingUp,
    Mood,
    LibraryMusic,
    Settings,
    Person,
    MoreVert,
    WindowMinimize,
    WindowMaximize,
    WindowRestore,
}

impl MaterialIcon {
    pub const ALL: [Self; 50] = [
        Self::Home,
        Self::HomeFilled,
        Self::Explore,
        Self::ExploreFilled,
        Self::Search,
        Self::Queue,
        Self::Lyrics,
        Self::LyricsFilled,
        Self::Download,
        Self::Equalizer,
        Self::Plugins,
        Self::PluginsFilled,
        Self::Play,
        Self::Pause,
        Self::SkipPrev,
        Self::SkipNext,
        Self::Shuffle,
        Self::Repeat,
        Self::RepeatOne,
        Self::VolumeUp,
        Self::VolumeOff,
        Self::Refresh,
        Self::Palette,
        Self::MiniPlayer,
        Self::Expand,
        Self::Back,
        Self::Add,
        Self::Delete,
        Self::MusicNote,
        Self::Radio,
        Self::Check,
        Self::Key,
        Self::Save,
        Self::Tune,
        Self::Menu,
        Self::ChevronLeft,
        Self::ChevronRight,
        Self::ArrowDropUp,
        Self::ArrowDropDown,
        Self::Close,
        Self::NewReleases,
        Self::TrendingUp,
        Self::Mood,
        Self::LibraryMusic,
        Self::Settings,
        Self::Person,
        Self::MoreVert,
        Self::WindowMinimize,
        Self::WindowMaximize,
        Self::WindowRestore,
    ];

    /// Virtual GPUI asset path passed to `gpui::svg().path(...)`.
    pub const fn asset_path(self) -> &'static str {
        match self {
            Self::Home => "icons/home.svg",
            Self::HomeFilled => "icons/home_filled.svg",
            Self::Explore => "icons/explore.svg",
            Self::ExploreFilled => "icons/explore_filled.svg",
            Self::Search => "icons/search.svg",
            Self::Queue => "icons/queue.svg",
            Self::Lyrics => "icons/lyrics.svg",
            Self::LyricsFilled => "icons/lyrics_filled.svg",
            Self::Download => "icons/download.svg",
            Self::Equalizer => "icons/equalizer.svg",
            Self::Plugins => "icons/plugins.svg",
            Self::PluginsFilled => "icons/plugins_filled.svg",
            Self::Play => "icons/play.svg",
            Self::Pause => "icons/pause.svg",
            Self::SkipPrev => "icons/skip_prev.svg",
            Self::SkipNext => "icons/skip_next.svg",
            Self::Shuffle => "icons/shuffle.svg",
            Self::Repeat => "icons/repeat.svg",
            Self::RepeatOne => "icons/repeat_one.svg",
            Self::VolumeUp => "icons/volume_up.svg",
            Self::VolumeOff => "icons/volume_off.svg",
            Self::Refresh => "icons/refresh.svg",
            Self::Palette => "icons/palette.svg",
            Self::MiniPlayer => "icons/mini_player.svg",
            Self::Expand => "icons/expand.svg",
            Self::Back => "icons/back.svg",
            Self::Add => "icons/add.svg",
            Self::Delete => "icons/delete.svg",
            Self::MusicNote => "icons/music_note.svg",
            Self::Radio => "icons/radio.svg",
            Self::Check => "icons/check.svg",
            Self::Key => "icons/key.svg",
            Self::Save => "icons/save.svg",
            Self::Tune => "icons/tune.svg",
            Self::Menu => "icons/menu.svg",
            Self::ChevronLeft => "icons/chevron_left.svg",
            Self::ChevronRight => "icons/chevron_right.svg",
            Self::ArrowDropUp => "icons/arrow_drop_up.svg",
            Self::ArrowDropDown => "icons/arrow_drop_down.svg",
            Self::Close => "icons/close.svg",
            Self::NewReleases => "icons/new_releases.svg",
            Self::TrendingUp => "icons/trending_up.svg",
            Self::Mood => "icons/mood.svg",
            Self::LibraryMusic => "icons/library_music.svg",
            Self::Settings => "icons/settings.svg",
            Self::Person => "icons/person.svg",
            Self::MoreVert => "icons/more_vert.svg",
            Self::WindowMinimize => "icons/window_minimize.svg",
            Self::WindowMaximize => "icons/window_maximize.svg",
            Self::WindowRestore => "icons/window_restore.svg",
        }
    }

    /// Raw SVG markup from `md-icons` (`rounded` / `rounded::filled`).
    pub const fn svg_data(self) -> &'static str {
        match self {
            Self::Home => rounded::ICON_HOME,
            Self::HomeFilled => rounded::filled::ICON_HOME,
            Self::Explore => rounded::ICON_EXPLORE,
            Self::ExploreFilled => rounded::filled::ICON_EXPLORE,
            Self::Search => rounded::ICON_SEARCH,
            Self::Queue => rounded::ICON_QUEUE_MUSIC,
            Self::Lyrics => rounded::ICON_LYRICS,
            Self::LyricsFilled => rounded::filled::ICON_LYRICS,
            Self::Download => rounded::ICON_DOWNLOAD,
            Self::Equalizer => rounded::ICON_EQUALIZER,
            Self::Plugins => rounded::ICON_EXTENSION,
            Self::PluginsFilled => rounded::filled::ICON_EXTENSION,
            Self::Play => rounded::filled::ICON_PLAY_ARROW,
            Self::Pause => rounded::filled::ICON_PAUSE,
            Self::SkipPrev => rounded::filled::ICON_SKIP_PREVIOUS,
            Self::SkipNext => rounded::filled::ICON_SKIP_NEXT,
            Self::Shuffle => rounded::ICON_SHUFFLE,
            Self::Repeat => rounded::ICON_REPEAT,
            Self::RepeatOne => rounded::ICON_REPEAT_ONE,
            Self::VolumeUp => rounded::ICON_VOLUME_UP,
            Self::VolumeOff => rounded::ICON_VOLUME_OFF,
            Self::Refresh => rounded::ICON_REFRESH,
            Self::Palette => rounded::ICON_PALETTE,
            Self::MiniPlayer => rounded::ICON_PIP,
            Self::Expand => rounded::ICON_OPEN_IN_FULL,
            Self::Back => rounded::ICON_ARROW_BACK,
            Self::Add => rounded::ICON_ADD,
            Self::Delete => rounded::ICON_DELETE,
            Self::MusicNote => rounded::ICON_MUSIC_NOTE,
            Self::Radio => rounded::ICON_RADIO,
            Self::Check => rounded::ICON_CHECK,
            Self::Key => rounded::ICON_KEY,
            Self::Save => rounded::ICON_SAVE,
            Self::Tune => rounded::ICON_TUNE,
            Self::Menu => rounded::ICON_MENU,
            Self::ChevronLeft => rounded::ICON_CHEVRON_LEFT,
            Self::ChevronRight => rounded::ICON_CHEVRON_RIGHT,
            Self::ArrowDropUp => rounded::ICON_ARROW_DROP_UP,
            Self::ArrowDropDown => rounded::ICON_ARROW_DROP_DOWN,
            Self::Close => rounded::ICON_CLOSE,
            Self::NewReleases => rounded::ICON_NEW_RELEASES,
            Self::TrendingUp => rounded::ICON_TRENDING_UP,
            Self::Mood => rounded::ICON_MOOD,
            Self::LibraryMusic => rounded::ICON_LIBRARY_MUSIC,
            Self::Settings => rounded::ICON_SETTINGS,
            Self::Person => rounded::ICON_PERSON,
            Self::MoreVert => rounded::ICON_MORE_VERT,
            Self::WindowMinimize => rounded::ICON_REMOVE,
            Self::WindowMaximize => rounded::ICON_CROP_SQUARE,
            Self::WindowRestore => rounded::ICON_FILTER_NONE,
        }
    }

    pub fn from_asset_path(path: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|icon| icon.asset_path() == path)
    }
}

/// In-memory GPUI [`AssetSource`] serving embedded Material 3 SVG icons.
pub struct MaterialAssetSource;

impl AssetSource for MaterialAssetSource {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(MaterialIcon::from_asset_path(path)
            .map(|icon| Cow::Borrowed(icon.svg_data().as_bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        if path.is_empty() || path == "icons" || path == "icons/" {
            Ok(MaterialIcon::ALL
                .into_iter()
                .map(|icon| SharedString::from(icon.asset_path()))
                .collect())
        } else {
            Ok(Vec::new())
        }
    }
}

/// Renders a monochrome Material 3 icon tinted with `color`.
pub fn material_icon(icon: MaterialIcon, size_px: f32, color: Rgba) -> Svg {
    svg()
        .path(icon.asset_path())
        .size(px(size_px))
        .flex_shrink_0()
        .text_color(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_material_icons_round_trip_and_contain_svg_markup() {
        let source = MaterialAssetSource;
        let listed = source.list("icons").unwrap();
        assert_eq!(listed.len(), MaterialIcon::ALL.len());

        for icon in MaterialIcon::ALL {
            let bytes = source.load(icon.asset_path()).unwrap().expect("icon exists");
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(text.starts_with("<svg"));
        }
    }
}
