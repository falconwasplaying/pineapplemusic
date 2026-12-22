//! Entry point for the `pineapplemusic` native GPUI YouTube Music desktop client.

mod app;
mod components;
mod http_client;
mod icons;
mod image_cache;
mod live_views;
mod state;
mod theme;
mod views;
mod webview_bridge;

use std::sync::Arc;

use gpui::{
    App, AppContext, Bounds, DisplayId, TitlebarOptions, WindowBounds, WindowDecorations,
    WindowOptions, point, prelude::*, px, size,
};
use gpui_platform::application;
use pm_core::{AppConfig, PluginHost, WindowConfig};
use pm_plugins::register_builtin_plugins;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tracing::warn;

use crate::app::{PineappleApp, bind_app_keys};
use crate::components::bind_text_input_keys;
use crate::http_client::ReqwestHttpClient;
use crate::icons::MaterialAssetSource;

fn resolve_startup_window(cfg: &WindowConfig, cx: &App) -> (WindowBounds, Option<DisplayId>) {
    let (w, h) = cfg.clamped_size();
    let (bounds, display_id) = match (cfg.x, cfg.y) {
        (Some(x), Some(y)) => {
            let candidate = Bounds {
                origin: point(px(x), px(y)),
                size: size(px(w), px(h)),
            };
            if let Some(display) = cx
                .displays()
                .into_iter()
                .find(|d| d.bounds().contains(&candidate.center()))
            {
                (candidate, Some(display.id()))
            } else {
                let primary = cx.primary_display();
                let (max_w, max_h) = primary
                    .as_ref()
                    .map(|d| {
                        (
                            f32::from(d.visible_bounds().size.width),
                            f32::from(d.visible_bounds().size.height),
                        )
                    })
                    .unwrap_or((1920.0, 1080.0));
                let clamped = size(px(w.min(max_w).max(640.0)), px(h.min(max_h).max(480.0)));
                (
                    Bounds::centered(None, clamped, cx),
                    primary.map(|d| d.id()),
                )
            }
        }
        _ => (Bounds::centered(None, size(px(w), px(h)), cx), None),
    };

    let window_bounds = if cfg.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    (window_bounds, display_id)
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,innertube_rs=warn")),
        )
        .init();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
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

    application()
        .with_assets(MaterialAssetSource)
        .with_http_client(ReqwestHttpClient::new(rt_handle))
        .run(move |cx| {
            bind_app_keys(cx);
            bind_text_input_keys(cx);

            let (window_bounds, display_id) = resolve_startup_window(&config.window, cx);
            let rt = runtime_opt.take().expect("runtime initialized once");
            let cmd_rx = plugin_cmd_rx_opt.take().expect("cmd_rx initialized once");
            let host = plugin_host.clone();
            let lyrics = lyrics_plugin.clone();
            let cfg = config.clone();
            let cfg_path = config_path.clone();
            let media_controls = media_controls.clone();

            cx.open_window(
                WindowOptions {
                    window_bounds: Some(window_bounds),
                    display_id,
                    titlebar: Some(TitlebarOptions {
                        title: Some("Pineapple Music".into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    window_decorations: Some(WindowDecorations::Client),
                    ..Default::default()
                },
                move |window, cx| {
                    let mut main_hwnd = None;
                    if let Ok(handle) = HasWindowHandle::window_handle(window) {
                        if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                            let raw = win32.hwnd.get();
                            main_hwnd = Some(raw);
                            media_controls.set_window_hwnd(raw);
                        }
                    }
                    let app = cx.new(|cx| {
                        PineappleApp::new(
                            rt,
                            cfg_path,
                            cfg,
                            host,
                            lyrics,
                            cmd_rx,
                            main_hwnd,
                            window,
                            cx,
                        )
                    });
                    let app_for_close = app.clone();
                    window.on_window_should_close(cx, move |window, cx| {
                        app_for_close.update(cx, |this, _| {
                            this.record_window_bounds(window, true);
                            this.flush_config_now();
                        });
                        true
                    });
                    let focus_handle = app.read(cx).focus_handle.clone();
                    window.focus(&focus_handle, cx);
                    app
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
