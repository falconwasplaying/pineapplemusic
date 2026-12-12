//! Built-in Pear Desktop-inspired plugins for `pineapplemusic`.

pub mod discord_rpc;
pub mod downloader;
pub mod lyrics;
pub mod media_controls;
pub mod scrobbler;
pub mod sponsorblock;

use std::sync::Arc;

use pm_core::{AppConfig, PluginHost};
use pm_ytm::YtmClient;

pub use discord_rpc::DiscordRpcPlugin;
pub use downloader::{
    DownloadError, DownloaderPlugin, download_track, find_downloaded_track, list_downloaded_files,
};
pub use lyrics::LyricsPlugin;
pub use media_controls::MediaControlsPlugin;
pub use scrobbler::ScrobblerPlugin;
pub use sponsorblock::SponsorBlockPlugin;

/// Handles to built-in plugins that accept runtime updates after startup.
#[derive(Clone)]
pub struct BuiltinPlugins {
    pub media_controls: Arc<MediaControlsPlugin>,
    pub lyrics: Arc<LyricsPlugin>,
}

/// Registers all built-in plugins on `host` and returns handles for runtime wiring
/// (such as supplying the Win32 `HWND` and live `YtmClient`).
pub async fn register_builtin_plugins(
    host: &PluginHost,
    config: &AppConfig,
    ytm: Option<YtmClient>,
    initial_hwnd: Option<isize>,
) -> BuiltinPlugins {
    let media_controls = Arc::new(MediaControlsPlugin::new(initial_hwnd));
    let lyrics = Arc::new(LyricsPlugin::new(ytm));

    host.register(Arc::new(SponsorBlockPlugin::new()), config)
        .await;
    host.register(media_controls.clone(), config).await;
    host.register(lyrics.clone(), config).await;
    host.register(Arc::new(DiscordRpcPlugin::new()), config)
        .await;
    host.register(Arc::new(DownloaderPlugin), config).await;
    host.register(Arc::new(ScrobblerPlugin::new()), config).await;

    BuiltinPlugins {
        media_controls,
        lyrics,
    }
}
