//! Core domain models, configuration, and plugin abstractions for `pineapplemusic`.

pub mod config;
pub mod model;
pub mod plugin;

pub use config::{
    AppConfig, AudioConfig, AudioQuality, PluginEntryConfig, ThemeConfig, WindowConfig,
};
pub use model::{
    AlbumRef, AlbumSummary, ArtistRef, ArtistSummary, HomeChip, HomeFeed, HomeSection, LyricLine,
    Lyrics, PlaybackSnapshot, PlaybackStatus, PlaylistSummary, QueueState, RepeatMode,
    SearchResults, Thumbnail, Track, format_duration,
};
pub use plugin::{
    Plugin, PluginCategory, PluginCommand, PluginContext, PluginEvent, PluginHost, PluginMetadata,
};
