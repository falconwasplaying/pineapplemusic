//! Entry point for the `pineapplemusic` native GPUI YouTube Music desktop client.

mod app;
mod components;
mod http_client;
mod icons;
mod state;
mod theme;
mod views;

use std::sync::Arc;

use gpui::{
    AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use pm_core::{AppConfig, PluginHost};
use pm_plugins::register_builtin_plugins;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tracing::warn;

use crate::app::{PineappleApp, bind_app_keys};
use crate::components::bind_text_input_keys;
use crate::http_client::ReqwestHttpClient;
use crate::icons::MaterialAssetSource;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,innertube_rs=warn")),
        )
        .init();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to initialize tokio runtime");

    let config_path = AppConfig::default_config_path();
    let config = match AppConfig::load_or_default(&config_path) {
        Ok(cfg) => cfg,
        Err(err) => {
            warn!(%err, "failed to load config, falling back to defaults");
            AppConfig::default()
        }
    };

    let (plugin_host, plugin_cmd_rx) = PluginHost::new();
    let plugin_host = Arc::new(plugin_host);
    let builtins =
        runtime.block_on(register_builtin_plugins(&plugin_host, &config, None, None));
    let media_controls = builtins.media_controls;
    let lyrics_plugin = builtins.lyrics;

    let rt_handle = runtime.handle().clone();
    let mut runtime_opt = Some(runtime);
    let mut plugin_cmd_rx_opt = Some(plugin_cmd_rx);

    Application::new()
        .with_assets(MaterialAssetSource)
        .with_http_client(ReqwestHttpClient::new(rt_handle))
        .run(move |cx| {
            bind_app_keys(cx);
            bind_text_input_keys(cx);

            let bounds = Bounds::centered(None, size(px(1180.0), px(760.0)), cx);
            let rt = runtime_opt.take().expect("runtime initialized once");
            let cmd_rx = plugin_cmd_rx_opt.take().expect("cmd_rx initialized once");
            let host = plugin_host.clone();
            let lyrics = lyrics_plugin.clone();
            let cfg = config.clone();
            let cfg_path = config_path.clone();

            let window = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        titlebar: Some(TitlebarOptions {
                            title: Some("Pineapple Music".into()),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                    move |_window, cx| {
                        cx.new(|cx| {
                            PineappleApp::new(rt, cfg_path, cfg, host, lyrics, cmd_rx, cx)
                        })
                    },
                )
                .expect("failed to open main window");

            window
                .update(cx, |view, window, cx| {
                    if let Ok(handle) = HasWindowHandle::window_handle(window) {
                        if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                            media_controls.set_window_hwnd(win32.hwnd.get());
                        }
                    }
                    window.focus(&view.focus_handle);
                    cx.activate(true);
                })
                .expect("failed to configure main window");
        });
}
