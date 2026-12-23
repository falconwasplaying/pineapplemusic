//! Always-running Windows Edge WebView2 bridge for Google Sign-In, persisted session cookies,
//! and headless web-player audio URL fallback (`audio/mp4` / `itag=140`).
//!
//! Design goals:
//! - Single shared `CoreWebView2Environment` and single WebView2 controller on a dedicated Win32
//!   STA thread (zero polling: sleeps in `GetMessageW` at ~0% CPU when idle).
//! - Parks on a 1 KB synthetic HTML shell intercepted at `https://music.youtube.com/__pm_worker`
//!   so the session stays warm in RAM without keeping the Polymer DOM, images, or `<video>` alive.
//! - Uses a separate top-level Win32 window for interactive Sign-In (zero HWND airspace clipping
//!   with GPUI's DirectX11 surface).
//! - Avoids `MemoryUsageTargetLevel::Low` (which can swap pages to disk) and `--disable-gpu`
//!   (which can trigger SwiftShader CPU spikes or break BotGuard WebGL checks).

/// Events emitted by the persistent WebView2 bridge back to [`crate::app::PineappleApp`].
#[derive(Debug, Clone)]
pub enum WebViewEvent {
    Ready,
    Unavailable(String),
    CookiesUpdated(Option<String>),
    SignInHidden,
    StreamResolved {
        video_id: String,
        url: String,
        user_agent: String,
        mime_type: String,
    },
    StreamResolveFailed {
        video_id: String,
        error: String,
    },
}

/// Checks whether a URL belongs to `https://music.youtube.com` (excluding Google login hosts).
#[cfg(any(windows, test))]
pub(crate) fn is_music_origin(uri: &str) -> bool {
    uri.starts_with("https://music.youtube.com/") || uri == "https://music.youtube.com"
}

/// Returns `true` when a document navigation during Google Sign-In has landed on `music.youtube.com`
/// (excluding any cookie/auth handshake paths) so we can serve a lightweight dark shell instead
/// of loading the full YouTube Music SPA inside the login popup.
#[cfg(any(windows, test))]
pub(crate) fn should_intercept_signin_document(uri: &str) -> bool {
    is_music_origin(uri)
        && !uri.contains("CheckCookie")
        && !uri.contains("SetSID")
        && !uri.contains("RotateCookies")
        && !uri.contains("/signin")
}

/// Returns `true` when Google has redirected to an optional post-sign-in upsell/interstitial
/// (e.g. home address prompt) so we can check if `music.youtube.com` cookies are already issued
/// and close the popup immediately when possible.
#[cfg(any(windows, test))]
pub(crate) fn is_post_login_interstitial(uri: &str) -> bool {
    uri.starts_with("https://gds.google.com/")
        || uri.starts_with("https://myaccount.google.com/")
        || uri.starts_with("https://accounts.google.com/interstitials/")
        || uri.starts_with("https://accounts.google.com/signin/chrome/sync")
}

/// Assembles a `Cookie` request header when authenticated YouTube Music cookies are present.
#[cfg(any(windows, test))]
pub(crate) fn build_cookie_header(pairs: &[(String, String)]) -> Option<String> {
    let has_sapisid = pairs.iter().any(|(k, v)| {
        !v.is_empty()
            && matches!(
                k.as_str(),
                "SAPISID" | "__Secure-3PAPISID" | "__Secure-1PAPISID"
            )
    });
    let has_sid_pair = pairs.iter().any(|(k, v)| k == "SID" && !v.is_empty())
        && pairs.iter().any(|(k, v)| k == "APISID" && !v.is_empty());
    if !has_sapisid && !has_sid_pair {
        return None;
    }

    let header = pairs
        .iter()
        .filter(|(k, v)| !k.is_empty() && !v.is_empty())
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    (!header.is_empty()).then_some(header)
}

/// Strips transient player byte-range query parameters (`range`, `rn`, `rbuf`) so `pm-ytm`/`pm-audio`
/// can control progressive `1 MB` chunking from byte 0 cleanly.
#[cfg(any(windows, test))]
pub(crate) fn strip_range_params(url: &str) -> String {
    let Ok(mut parsed) = reqwest::Url::parse(url) else {
        return url.to_owned();
    };
    let kept: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(k, _)| !matches!(k.as_ref(), "range" | "rn" | "rbuf"))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    parsed.set_query(None);
    if !kept.is_empty() {
        let mut pairs = parsed.query_pairs_mut();
        for (k, v) in kept {
            pairs.append_pair(&k, &v);
        }
    }
    parsed.into()
}

/// Matches a `googlevideo.com/videoplayback` request carrying an MP4/AAC audio stream compatible
/// with `pm-audio` (`rodio`/`symphonia` MP4 demuxer; excludes WebM/Opus and video-only streams).
#[cfg(any(windows, test))]
pub(crate) fn match_mp4_audio_stream(uri: &str) -> Option<&'static str> {
    if !uri.contains("googlevideo.com/videoplayback") {
        return None;
    }
    let lower = uri.to_ascii_lowercase();
    let is_mp4_mime = lower.contains("mime=audio%2fmp4") || lower.contains("mime=audio/mp4");
    let is_mp4_audio_itag = lower.contains("itag=140")
        || lower.contains("itag=139")
        || lower.contains("itag=141");
    let is_video = lower.contains("mime=video%2f") || lower.contains("mime=video/");
    if !is_video && (is_mp4_mime || is_mp4_audio_itag) {
        Some("audio/mp4")
    } else {
        None
    }
}

#[cfg(windows)]
mod imp {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::mpsc as std_mpsc;
    use std::thread::JoinHandle;

    use tokio::sync::mpsc;
    use tracing::{debug, info, warn};
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET,
        CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2_2, ICoreWebView2_8,
        ICoreWebView2Controller, ICoreWebView2Environment, ICoreWebView2Settings,
    };
    use webview2_com::{
        AddScriptToExecuteOnDocumentCreatedCompletedHandler, CoreWebView2EnvironmentOptions,
        CreateCoreWebView2ControllerCompletedHandler,
        CreateCoreWebView2EnvironmentCompletedHandler, GetCookiesCompletedHandler,
        NavigationCompletedEventHandler, NavigationStartingEventHandler,
        NewWindowRequestedEventHandler, WebResourceRequestedEventHandler, take_pwstr,
        wait_with_pump,
    };
    use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::CreateSolidBrush;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::SHCreateMemStream;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetMessageW, GetWindowRect, KillTimer, LoadCursorW, MSG, PostMessageW, PostQuitMessage,
        RegisterClassExW, SW_HIDE, SW_SHOW, SetForegroundWindow, SetTimer, SetWindowPos,
        ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_DESTROY, WM_SIZE,
        WM_TIMER, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
    };
    use windows::core::{HSTRING, Interface, PCWSTR, PWSTR, w};

    use super::{
        WebViewEvent, build_cookie_header, is_music_origin, is_post_login_interstitial,
        match_mp4_audio_stream, should_intercept_signin_document, strip_range_params,
    };

    // Park on `about:blank` when idle so Chromium tears down the Google login / YouTube Music
    // renderer heap, GPU textures, and AudioService while keeping the browser process & cookies warm.
    const PARKED_URL: &str = "about:blank";
    const SIGN_IN_FINISH_HTML: &str = "<!doctype html><html><head><meta charset=utf-8><title>Signing in…</title><style>html,body{margin:0;height:100%;background:#030303;color:#f1f1f1;font-family:'Segoe UI',sans-serif;display:flex;align-items:center;justify-content:center;font-size:14px}</style></head><body>Finishing sign-in…</body></html>";
    const SIGN_IN_URL: &str =
        "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fmusic.youtube.com%2F";
    const MUSIC_COOKIE_URI: &str = "https://music.youtube.com";

    // Balanced flags keeping WebView2 always on with zero disk swap-outs or SwiftShader CPU churn.
    // `max-old-space-size=256` is only a ceiling (idle `about:blank` stays minimal) while giving
    // Google Sign-In headroom so it avoids GC/OOM stalls.
    const BROWSER_ARGS: &str = concat!(
        "--renderer-process-limit=1 ",
        "--process-per-site ",
        "--no-first-run ",
        "--disable-extensions ",
        "--disable-background-networking ",
        "--disable-component-update ",
        "--disable-default-apps ",
        "--disable-sync ",
        "--disable-translate ",
        "--disable-features=msEdgeSidebarV2,OptimizationHints,MediaRouter,AutofillServerCommunication,HeavyAdIntervention,InterestFeedV2,msHubApps,Translate,BackForwardCache,SpareRendererForSitePerProcess ",
        "--mute-audio ",
        "--disk-cache-size=16777216 ",
        "--js-flags=\"--max-old-space-size=256\""
    );

    // Forces YouTube's web player to pick MP4/AAC (supported by `pm-audio`) and prevents audio/video decoding.
    const RESOLVE_INIT_SCRIPT: &str = r#"
(() => {
  try {
    if (window.MediaSource && MediaSource.isTypeSupported) {
      const orig = MediaSource.isTypeSupported.bind(MediaSource);
      MediaSource.isTypeSupported = (mime) => {
        if (typeof mime === 'string') {
          const m = mime.toLowerCase();
          if (m.includes('webm') || m.includes('opus') || m.includes('vp8') || m.includes('vp9') || m.includes('av01')) {
            return false;
          }
        }
        return orig(mime);
      };
    }
    const muteLoop = () => {
      for (const el of document.querySelectorAll('video,audio')) {
        el.muted = true;
        try { el.pause(); } catch (_) {}
      }
    };
    const obs = new MutationObserver(muteLoop);
    obs.observe(document.documentElement || document, { childList: true, subtree: true });
    setInterval(muteLoop, 150);
  } catch (_) {}
})();
"#;

    const WM_APP_CMD: u32 = WM_APP + 42;
    const RESOLVE_TIMER_ID: usize = 1;
    const RESOLVE_TIMEOUT_MS: u32 = 12_000;
    const POPUP_WIDTH: i32 = 520;
    const POPUP_HEIGHT: i32 = 720;

    enum BridgeCmd {
        ShowSignIn,
        SignOut,
        ResolveStream { video_id: String },
        Quit,
    }

    enum BridgeMode {
        Idle,
        SignIn,
        Resolving {
            video_id: String,
            script_token: Option<String>,
        },
    }

    struct BridgeState {
        hwnd: HWND,
        parent_hwnd: Option<isize>,
        env: ICoreWebView2Environment,
        controller: ICoreWebView2Controller,
        webview: ICoreWebView2,
        event_tx: mpsc::UnboundedSender<WebViewEvent>,
        mode: BridgeMode,
    }

    impl BridgeState {
        fn sync_bounds(&self) {
            unsafe {
                let mut rect = RECT::default();
                let _ = GetClientRect(self.hwnd, &mut rect);
                let _ = self.controller.SetBounds(rect);
            }
        }

        fn take_resolve_cleanup(&mut self) -> Option<String> {
            if let BridgeMode::Resolving { script_token, .. } = &mut self.mode {
                script_token.take()
            } else {
                None
            }
        }

        fn remove_script(webview: &ICoreWebView2, token: Option<String>) {
            if let Some(token) = token
                && !token.is_empty()
            {
                unsafe {
                    let _ = webview.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(token));
                }
            }
        }

        fn navigate_url(webview: &ICoreWebView2, url: &str) {
            unsafe {
                let _ = webview.Navigate(&HSTRING::from(url));
            }
        }

        fn park_worker(state: &Rc<RefCell<Self>>) {
            // Drop the RefMut before any Win32/COM call because `ShowWindow` can synchronously
            // dispatch `WM_SIZE` back into `wnd_proc` on the same STA thread.
            let (hwnd, controller, webview, script_token) = {
                let mut st = state.borrow_mut();
                let script_token = st.take_resolve_cleanup();
                st.mode = BridgeMode::Idle;
                (
                    st.hwnd,
                    st.controller.clone(),
                    st.webview.clone(),
                    script_token,
                )
            };
            Self::remove_script(&webview, script_token);
            unsafe {
                let _ = KillTimer(Some(hwnd), RESOLVE_TIMER_ID);
                let _ = controller.SetIsVisible(false);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            Self::navigate_url(&webview, PARKED_URL);
        }

        fn fetch_cookies(state: &Rc<RefCell<Self>>, park_if_authed: bool, emit_always: bool) {
            let webview = state.borrow().webview.clone();
            let Ok(wv2) = webview.cast::<ICoreWebView2_2>() else {
                return;
            };
            let Ok(manager) = (unsafe { wv2.CookieManager() }) else {
                return;
            };
            let state_cb = state.clone();
            let handler = GetCookiesCompletedHandler::create(Box::new(move |hr, list| {
                if hr.is_err() {
                    return Ok(());
                }
                let mut pairs = Vec::new();
                if let Some(list) = list {
                    let mut count = 0u32;
                    unsafe {
                        let _ = list.Count(&mut count);
                        for i in 0..count {
                            if let Ok(cookie) = list.GetValueAtIndex(i) {
                                let mut name_raw = PWSTR::null();
                                let mut val_raw = PWSTR::null();
                                if cookie.Name(&mut name_raw).is_ok()
                                    && cookie.Value(&mut val_raw).is_ok()
                                {
                                    pairs.push((take_pwstr(name_raw), take_pwstr(val_raw)));
                                }
                            }
                        }
                    }
                }
                let header = build_cookie_header(&pairs);
                let is_authed = header.is_some();
                let (event_tx, should_park) = {
                    let st = state_cb.borrow();
                    (
                        st.event_tx.clone(),
                        park_if_authed && is_authed && matches!(st.mode, BridgeMode::SignIn),
                    )
                };
                if emit_always || is_authed {
                    let _ = event_tx.send(WebViewEvent::CookiesUpdated(header));
                }
                if should_park {
                    Self::park_worker(&state_cb);
                    let _ = event_tx.send(WebViewEvent::SignInHidden);
                }
                Ok(())
            }));
            unsafe {
                let _ = manager.GetCookies(&HSTRING::from(MUSIC_COOKIE_URI), &handler);
            }
        }

        fn show_sign_in(state: &Rc<RefCell<Self>>) {
            let (hwnd, parent_hwnd, controller, webview, event_tx, script_token, cancelled_id) = {
                let mut st = state.borrow_mut();
                let cancelled_id = match &st.mode {
                    BridgeMode::Resolving { video_id, .. } => Some(video_id.clone()),
                    _ => None,
                };
                let script_token = st.take_resolve_cleanup();
                st.mode = BridgeMode::SignIn;
                (
                    st.hwnd,
                    st.parent_hwnd,
                    st.controller.clone(),
                    st.webview.clone(),
                    st.event_tx.clone(),
                    script_token,
                    cancelled_id,
                )
            };
            if let Some(id) = cancelled_id {
                let _ = event_tx.send(WebViewEvent::StreamResolveFailed {
                    video_id: id,
                    error: "cancelled for sign-in".to_owned(),
                });
            }
            Self::remove_script(&webview, script_token);
            unsafe {
                let _ = KillTimer(Some(hwnd), RESOLVE_TIMER_ID);
                let mut x = 160;
                let mut y = 100;
                if let Some(parent_raw) = parent_hwnd {
                    let parent = HWND(parent_raw as *mut c_void);
                    let mut pr = RECT::default();
                    if GetWindowRect(parent, &mut pr).is_ok() {
                        x = pr.left + ((pr.right - pr.left - POPUP_WIDTH) / 2).max(20);
                        y = pr.top + ((pr.bottom - pr.top - POPUP_HEIGHT) / 2).max(20);
                    }
                }
                let _ = SetWindowPos(hwnd, None, x, y, POPUP_WIDTH, POPUP_HEIGHT, Default::default());
                let _ = ShowWindow(hwnd, SW_SHOW);
                let mut rect = RECT::default();
                let _ = GetClientRect(hwnd, &mut rect);
                let _ = controller.SetBounds(rect);
                let _ = controller.SetIsVisible(true);
                let _ = SetForegroundWindow(hwnd);
            }
            Self::navigate_url(&webview, SIGN_IN_URL);
        }

        fn sign_out(state: &Rc<RefCell<Self>>) {
            let (webview, event_tx) = {
                let st = state.borrow();
                (st.webview.clone(), st.event_tx.clone())
            };
            if let Ok(wv2) = webview.cast::<ICoreWebView2_2>()
                && let Ok(manager) = unsafe { wv2.CookieManager() }
            {
                let _ = unsafe { manager.DeleteAllCookies() };
            }
            let _ = event_tx.send(WebViewEvent::CookiesUpdated(None));
            Self::park_worker(state);
        }

        fn resolve_stream(state: &Rc<RefCell<Self>>, video_id: String) {
            let (hwnd, webview, event_tx, script_token, prev_id, blocked_by_signin) = {
                let mut st = state.borrow_mut();
                if matches!(st.mode, BridgeMode::SignIn) {
                    (
                        st.hwnd,
                        st.webview.clone(),
                        st.event_tx.clone(),
                        None,
                        None,
                        true,
                    )
                } else {
                    let prev_id = match &st.mode {
                        BridgeMode::Resolving { video_id: prev, .. } => Some(prev.clone()),
                        _ => None,
                    };
                    let script_token = st.take_resolve_cleanup();
                    st.mode = BridgeMode::Resolving {
                        video_id: video_id.clone(),
                        script_token: None,
                    };
                    (
                        st.hwnd,
                        st.webview.clone(),
                        st.event_tx.clone(),
                        script_token,
                        prev_id,
                        false,
                    )
                }
            };
            if blocked_by_signin {
                let _ = event_tx.send(WebViewEvent::StreamResolveFailed {
                    video_id,
                    error: "sign-in window is active".to_owned(),
                });
                return;
            }
            if let Some(prev_id) = prev_id {
                let _ = event_tx.send(WebViewEvent::StreamResolveFailed {
                    video_id: prev_id,
                    error: "superseded by newer track".to_owned(),
                });
            }
            Self::remove_script(&webview, script_token);
            unsafe {
                let _ = KillTimer(Some(hwnd), RESOLVE_TIMER_ID);
                let _ = SetTimer(Some(hwnd), RESOLVE_TIMER_ID, RESOLVE_TIMEOUT_MS, None);
            }

            let state_cb = state.clone();
            let target_id = video_id.clone();
            let handler =
                AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |hr, token_pcw| {
                    let token = if hr.is_ok() {
                        Some(token_pcw.to_string()).filter(|t| !t.is_empty())
                    } else {
                        None
                    };
                    let (wv, still_same) = {
                        let mut st = state_cb.borrow_mut();
                        let still_same = matches!(
                            &st.mode,
                            BridgeMode::Resolving { video_id: cur, .. } if cur == &target_id
                        );
                        if still_same
                            && let Some(t) = token.clone()
                            && let BridgeMode::Resolving { script_token, .. } = &mut st.mode
                        {
                            *script_token = Some(t);
                        }
                        (st.webview.clone(), still_same)
                    };
                    if !still_same {
                        Self::remove_script(&wv, token);
                        return Ok(());
                    }
                    Self::navigate_url(
                        &wv,
                        &format!("https://music.youtube.com/watch?v={target_id}&feature=share"),
                    );
                    Ok(())
                }));
            let res = unsafe {
                webview.AddScriptToExecuteOnDocumentCreated(
                    &HSTRING::from(RESOLVE_INIT_SCRIPT),
                    &handler,
                )
            };
            if res.is_err() {
                Self::navigate_url(
                    &webview,
                    &format!("https://music.youtube.com/watch?v={video_id}&feature=share"),
                );
            }
        }
    }

    struct WindowContext {
        cmd_rx: std_mpsc::Receiver<BridgeCmd>,
        state: RefCell<Option<Rc<RefCell<BridgeState>>>>,
    }

    thread_local! {
        static TLS_CTX: RefCell<Option<Rc<WindowContext>>> = const { RefCell::new(None) };
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_SIZE => {
                let state = TLS_CTX.with(|slot| {
                    slot.borrow()
                        .as_ref()
                        .and_then(|ctx| ctx.state.borrow().clone())
                });
                if let Some(st) = state
                    && let Ok(guard) = st.try_borrow()
                {
                    guard.sync_bounds();
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let state = TLS_CTX.with(|slot| {
                    slot.borrow()
                        .as_ref()
                        .and_then(|ctx| ctx.state.borrow().clone())
                });
                if let Some(st) = state {
                    let (was_signin, event_tx) = {
                        let guard = st.borrow();
                        (matches!(guard.mode, BridgeMode::SignIn), guard.event_tx.clone())
                    };
                    if was_signin {
                        BridgeState::fetch_cookies(&st, false, false);
                        BridgeState::park_worker(&st);
                        let _ = event_tx.send(WebViewEvent::SignInHidden);
                    } else {
                        BridgeState::park_worker(&st);
                    }
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == RESOLVE_TIMER_ID => {
                let state = TLS_CTX.with(|slot| {
                    slot.borrow()
                        .as_ref()
                        .and_then(|ctx| ctx.state.borrow().clone())
                });
                if let Some(st) = state {
                    let (timed_out_id, event_tx) = {
                        let guard = st.borrow();
                        let id = match &guard.mode {
                            BridgeMode::Resolving { video_id, .. } => Some(video_id.clone()),
                            _ => None,
                        };
                        (id, guard.event_tx.clone())
                    };
                    if let Some(video_id) = timed_out_id {
                        BridgeState::park_worker(&st);
                        let _ = event_tx.send(WebViewEvent::StreamResolveFailed {
                            video_id,
                            error: "web player did not expose an MP4 audio stream in time"
                                .to_owned(),
                        });
                    }
                }
                LRESULT(0)
            }
            WM_APP_CMD => {
                // Drain commands and clone the state handle before releasing TLS/RefCell borrows
                // so any synchronous Win32 message fired during execution can re-enter safely.
                let (cmds, state) = TLS_CTX.with(|slot| {
                    let slot_ref = slot.borrow();
                    let Some(ctx) = slot_ref.as_ref() else {
                        return (Vec::new(), None);
                    };
                    let mut cmds = Vec::new();
                    while let Ok(cmd) = ctx.cmd_rx.try_recv() {
                        cmds.push(cmd);
                    }
                    let state = ctx.state.borrow().clone();
                    (cmds, state)
                });
                let mut should_quit = false;
                for cmd in cmds {
                    match cmd {
                        BridgeCmd::Quit => {
                            should_quit = true;
                        }
                        BridgeCmd::ShowSignIn => {
                            if let Some(st) = &state {
                                BridgeState::show_sign_in(st);
                            }
                        }
                        BridgeCmd::SignOut => {
                            if let Some(st) = &state {
                                BridgeState::sign_out(st);
                            }
                        }
                        BridgeCmd::ResolveStream { video_id } => {
                            if let Some(st) = &state {
                                BridgeState::resolve_stream(st, video_id);
                            }
                        }
                    }
                }
                if should_quit {
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                TLS_CTX.with(|slot| {
                    if let Some(ctx) = slot.borrow().as_ref() {
                        ctx.state.borrow_mut().take();
                    }
                });
                unsafe {
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    fn install_handlers(state: &Rc<RefCell<BridgeState>>) {
        let webview = state.borrow().webview.clone();
        let env = state.borrow().env.clone();

        unsafe {
            let _ = webview.AddWebResourceRequestedFilter(
                w!("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
            );
            if let Ok(wv8) = webview.cast::<ICoreWebView2_8>() {
                let _ = wv8.SetIsMuted(true);
            }
            if let Ok(settings) = webview.Settings() {
                let _ = settings.SetAreDevToolsEnabled(false);
                let _ = settings.SetAreDefaultContextMenusEnabled(true);
                let _ = settings.SetIsStatusBarEnabled(false);
                let _ = ICoreWebView2Settings::SetIsZoomControlEnabled(&settings, false);
            }
        }

        // Intercept post-login `music.youtube.com` documents so the full SPA never renders inside
        // the Sign-In popup, and filter heavy assets during hidden stream resolution.
        let state_res = state.clone();
        let env_res = env.clone();
        let resource_handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let req = unsafe { args.Request()? };
            let mut uri_raw = PWSTR::null();
            unsafe { req.Uri(&mut uri_raw)? };
            let uri = take_pwstr(uri_raw);

            let (in_signin, resolving_id) = {
                let st = state_res.borrow();
                match &st.mode {
                    BridgeMode::SignIn => (true, None),
                    BridgeMode::Resolving { video_id, .. } => (false, Some(video_id.clone())),
                    BridgeMode::Idle => (false, None),
                }
            };

            let mut ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
            unsafe {
                let _ = args.ResourceContext(&mut ctx);
            }

            if in_signin
                && ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT
                && should_intercept_signin_document(&uri)
            {
                let html_bytes = SIGN_IN_FINISH_HTML.as_bytes();
                let stream = unsafe { SHCreateMemStream(Some(html_bytes)) };
                if let Ok(resp) = unsafe {
                    env_res.CreateWebResourceResponse(
                        stream.as_ref(),
                        200,
                        w!("OK"),
                        w!("Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store"),
                    )
                } {
                    unsafe {
                        let _ = args.SetResponse(&resp);
                    }
                }
                return Ok(());
            }

            let Some(video_id) = resolving_id else {
                return Ok(());
            };

            if let Some(mime_type) = match_mp4_audio_stream(&uri) {
                let user_agent = unsafe {
                    req.Headers()
                        .ok()
                        .and_then(|h| {
                            let mut ua_raw = PWSTR::null();
                            h.GetHeader(w!("User-Agent"), &mut ua_raw).ok()?;
                            Some(take_pwstr(ua_raw))
                        })
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| {
                            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36".to_owned()
                        })
                };
                if let Ok(empty_resp) = unsafe {
                    env_res.CreateWebResourceResponse(None, 204, w!("No Content"), PCWSTR::null())
                } {
                    unsafe {
                        let _ = args.SetResponse(&empty_resp);
                    }
                }
                let clean_url = strip_range_params(&uri);
                let event_tx = state_res.borrow().event_tx.clone();
                BridgeState::park_worker(&state_res);
                let _ = event_tx.send(WebViewEvent::StreamResolved {
                    video_id,
                    url: clean_url,
                    user_agent,
                    mime_type: mime_type.to_owned(),
                });
                return Ok(());
            }

            let is_heavy_asset = ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE
                || ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT
                || ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET
                || ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA
                || uri.contains("ytimg.com")
                || uri.contains("ggpht.com");
            if is_heavy_asset
                && let Ok(empty_resp) = unsafe {
                    env_res.CreateWebResourceResponse(None, 204, w!("No Content"), PCWSTR::null())
                }
            {
                unsafe {
                    let _ = args.SetResponse(&empty_resp);
                }
            }
            Ok(())
        }));
        let mut tok = 0i64;
        unsafe {
            let _ = webview.add_WebResourceRequested(&resource_handler, &mut tok);
        }

        // Cancel `music.youtube.com` top-level navigations during Sign-In before Service Workers
        // or HTML commits can render YouTube Music inside the popup, and peek cookies early on
        // Google upsell interstitials (e.g. `gds.google.com` home-address prompt).
        let state_start = state.clone();
        let nav_start_handler = NavigationStartingEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let in_signin = matches!(state_start.borrow().mode, BridgeMode::SignIn);
            if !in_signin {
                return Ok(());
            }
            let mut uri_raw = PWSTR::null();
            if unsafe { args.Uri(&mut uri_raw) }.is_ok() {
                let uri = take_pwstr(uri_raw);
                if should_intercept_signin_document(&uri) {
                    debug!(%uri, "cancelling music.youtube.com navigation during sign-in");
                    unsafe {
                        let _ = args.SetCancel(true);
                    }
                    BridgeState::fetch_cookies(&state_start, true, false);
                } else if is_post_login_interstitial(&uri) {
                    debug!(%uri, "post-login Google interstitial detected, checking cookies");
                    BridgeState::fetch_cookies(&state_start, true, false);
                }
            }
            Ok(())
        }));
        unsafe {
            let _ = webview.add_NavigationStarting(&nav_start_handler, &mut tok);
        }

        // Fallback cookie capture if Google lands on `music.youtube.com` or an interstitial.
        let state_nav = state.clone();
        let nav_handler = NavigationCompletedEventHandler::create(Box::new(move |wv, _| {
            let Some(wv) = wv else {
                return Ok(());
            };
            let in_signin = matches!(state_nav.borrow().mode, BridgeMode::SignIn);
            if !in_signin {
                return Ok(());
            }
            let mut uri_raw = PWSTR::null();
            if unsafe { wv.Source(&mut uri_raw) }.is_ok() {
                let uri = take_pwstr(uri_raw);
                if is_music_origin(&uri) || is_post_login_interstitial(&uri) {
                    debug!(%uri, "sign-in completed on target origin, reading cookies");
                    BridgeState::fetch_cookies(&state_nav, true, false);
                }
            }
            Ok(())
        }));
        unsafe {
            let _ = webview.add_NavigationCompleted(&nav_handler, &mut tok);
        }

        // Keep Google auth popups inside the same WebView window.
        let new_win_handler = NewWindowRequestedEventHandler::create(Box::new(move |wv, args| {
            let (Some(wv), Some(args)) = (wv, args) else {
                return Ok(());
            };
            let mut uri_raw = PWSTR::null();
            if unsafe { args.Uri(&mut uri_raw) }.is_ok() {
                let uri = take_pwstr(uri_raw);
                unsafe {
                    let _ = args.SetHandled(true);
                    let _ = wv.Navigate(&HSTRING::from(uri));
                }
            }
            Ok(())
        }));
        unsafe {
            let _ = webview.add_NewWindowRequested(&new_win_handler, &mut tok);
        }
    }

    fn run_sta_thread(
        user_data_dir: PathBuf,
        parent_hwnd: Option<isize>,
        cmd_rx: std_mpsc::Receiver<BridgeCmd>,
        event_tx: mpsc::UnboundedSender<WebViewEvent>,
        hwnd_slot: Arc<AtomicIsize>,
    ) {
        let _ = std::fs::create_dir_all(&user_data_dir);
        let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        if !com_ok {
            let _ = event_tx.send(WebViewEvent::Unavailable("COM init failed".to_owned()));
            return;
        }

        let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None).unwrap_or_default().into() };
        let class_name = w!("PineappleMusicWebViewHost");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            hCursor: unsafe { LoadCursorW(None, windows::Win32::UI::WindowsAndMessaging::IDC_ARROW).unwrap_or_default() },
            hbrBackground: unsafe { CreateSolidBrush(COLORREF(0x00030303)) },
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe {
            RegisterClassExW(&wc);
        }

        let hwnd = match unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class_name,
                w!("Sign in — Pineapple Music"),
                WS_OVERLAPPEDWINDOW,
                160,
                100,
                POPUP_WIDTH,
                POPUP_HEIGHT,
                None,
                None,
                Some(hinstance),
                None,
            )
        } {
            Ok(h) => h,
            Err(err) => {
                let _ = event_tx.send(WebViewEvent::Unavailable(format!(
                    "failed to create WebView host window: {err}"
                )));
                unsafe { CoUninitialize() };
                return;
            }
        };

        let ctx = Rc::new(WindowContext {
            cmd_rx,
            state: RefCell::new(None),
        });
        TLS_CTX.with(|slot| {
            *slot.borrow_mut() = Some(ctx.clone());
        });
        hwnd_slot.store(hwnd.0 as isize, Ordering::SeqCst);

        let options = CoreWebView2EnvironmentOptions::default();
        unsafe {
            options.set_additional_browser_arguments(BROWSER_ARGS.to_owned());
        }
        let options_iface: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2EnvironmentOptions =
            options.into();

        let (env_tx, env_rx) = std_mpsc::channel();
        let env_handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |hr, env| {
                let _ = env_tx.send(hr.map(|_| env));
                Ok(())
            },
        ));
        let user_data_h = HSTRING::from(user_data_dir.as_os_str());
        let env_start = unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                &user_data_h,
                &options_iface,
                &env_handler,
            )
        };
        let env = match env_start
            .map_err(|e| e.to_string())
            .and_then(|_| wait_with_pump(env_rx).map_err(|e| e.to_string()))
            .and_then(|r| r.map_err(|e| e.to_string()))
            .and_then(|opt| opt.ok_or_else(|| "WebView2 environment was null".to_owned()))
        {
            Ok(env) => env,
            Err(err) => {
                warn!(%err, "WebView2 unavailable");
                let _ = event_tx.send(WebViewEvent::Unavailable(err));
                unsafe {
                    let _ = DestroyWindow(hwnd);
                    CoUninitialize();
                }
                return;
            }
        };

        let (ctrl_tx, ctrl_rx) = std_mpsc::channel();
        let ctrl_handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |hr, ctrl| {
                let _ = ctrl_tx.send(hr.map(|_| ctrl));
                Ok(())
            },
        ));
        let ctrl_start = unsafe { env.CreateCoreWebView2Controller(hwnd, &ctrl_handler) };
        let controller = match ctrl_start
            .map_err(|e| e.to_string())
            .and_then(|_| wait_with_pump(ctrl_rx).map_err(|e| e.to_string()))
            .and_then(|r| r.map_err(|e| e.to_string()))
            .and_then(|opt| opt.ok_or_else(|| "WebView2 controller was null".to_owned()))
        {
            Ok(ctrl) => ctrl,
            Err(err) => {
                warn!(%err, "WebView2 controller init failed");
                let _ = event_tx.send(WebViewEvent::Unavailable(err));
                unsafe {
                    let _ = DestroyWindow(hwnd);
                    CoUninitialize();
                }
                return;
            }
        };

        let Ok(webview) = (unsafe { controller.CoreWebView2() }) else {
            let _ = event_tx.send(WebViewEvent::Unavailable(
                "failed to query CoreWebView2".to_owned(),
            ));
            unsafe {
                let _ = DestroyWindow(hwnd);
                CoUninitialize();
            }
            return;
        };

        unsafe {
            let _ = controller.SetIsVisible(false);
        }

        let state = Rc::new(RefCell::new(BridgeState {
            hwnd,
            parent_hwnd,
            env,
            controller,
            webview,
            event_tx: event_tx.clone(),
            mode: BridgeMode::Idle,
        }));
        *ctx.state.borrow_mut() = Some(state.clone());
        install_handlers(&state);
        let initial_wv = state.borrow().webview.clone();
        BridgeState::navigate_url(&initial_wv, PARKED_URL);
        info!("Persistent WebView2 worker initialized");
        let _ = event_tx.send(WebViewEvent::Ready);
        BridgeState::fetch_cookies(&state, false, false);

        // Drain any commands sent before initialization completed.
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_APP_CMD, WPARAM(0), LPARAM(0));
        }

        let mut msg = MSG::default();
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        TLS_CTX.with(|slot| {
            slot.borrow_mut().take();
        });
        hwnd_slot.store(0, Ordering::SeqCst);
        unsafe {
            CoUninitialize();
        }
    }

    /// Persistent handle to the background WebView2 STA thread.
    pub struct WebViewBridge {
        cmd_tx: std_mpsc::Sender<BridgeCmd>,
        hwnd: Arc<AtomicIsize>,
        thread: Option<JoinHandle<()>>,
    }

    impl WebViewBridge {
        pub fn spawn(
            user_data_dir: PathBuf,
            parent_hwnd: Option<isize>,
            event_tx: mpsc::UnboundedSender<WebViewEvent>,
        ) -> Self {
            let (cmd_tx, cmd_rx) = std_mpsc::channel();
            let hwnd = Arc::new(AtomicIsize::new(0));
            let hwnd_thread = hwnd.clone();
            let thread = std::thread::Builder::new()
                .name("pm-webview2".to_owned())
                .spawn(move || run_sta_thread(user_data_dir, parent_hwnd, cmd_rx, event_tx, hwnd_thread))
                .ok();
            Self {
                cmd_tx,
                hwnd,
                thread,
            }
        }

        fn send(&self, cmd: BridgeCmd) {
            let _ = self.cmd_tx.send(cmd);
            let raw = self.hwnd.load(Ordering::SeqCst);
            if raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(raw as *mut c_void)),
                        WM_APP_CMD,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }

        pub fn show_sign_in(&self) {
            self.send(BridgeCmd::ShowSignIn);
        }

        pub fn sign_out(&self) {
            self.send(BridgeCmd::SignOut);
        }

        pub fn resolve_stream(&self, video_id: String) {
            self.send(BridgeCmd::ResolveStream { video_id });
        }
    }

    impl Drop for WebViewBridge {
        fn drop(&mut self) {
            self.send(BridgeCmd::Quit);
            if let Some(handle) = self.thread.take() {
                let _ = handle.join();
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::PathBuf;
    use tokio::sync::mpsc;

    use super::WebViewEvent;

    pub struct WebViewBridge;

    impl WebViewBridge {
        pub fn spawn(
            _user_data_dir: PathBuf,
            _parent_hwnd: Option<isize>,
            event_tx: mpsc::UnboundedSender<WebViewEvent>,
        ) -> Self {
            let _ = event_tx.send(WebViewEvent::Unavailable(
                "WebView2 bridge is only available on Windows".to_owned(),
            ));
            Self
        }

        pub fn show_sign_in(&self) {}
        pub fn sign_out(&self) {}
        pub fn resolve_stream(&self, video_id: String) {
            let _ = video_id;
        }
    }
}

pub use imp::WebViewBridge;

#[cfg(test)]
mod tests {
    use super::{
        build_cookie_header, is_music_origin, is_post_login_interstitial, match_mp4_audio_stream,
        should_intercept_signin_document, strip_range_params,
    };

    #[test]
    fn cookie_header_requires_auth_cookies() {
        let anon = vec![("VISITOR_INFO1_LIVE".into(), "abc".into())];
        assert!(build_cookie_header(&anon).is_none());

        let authed = vec![
            ("SAPISID".into(), "secret123".into()),
            ("SID".into(), "sidval".into()),
        ];
        assert_eq!(
            build_cookie_header(&authed).as_deref(),
            Some("SAPISID=secret123; SID=sidval")
        );
    }

    #[test]
    fn matches_only_mp4_audio_googlevideo_streams() {
        assert_eq!(
            match_mp4_audio_stream(
                "https://rr1---sn-foo.googlevideo.com/videoplayback?itag=140&mime=audio%2Fmp4&range=0-65535&rn=0"
            ),
            Some("audio/mp4")
        );
        assert_eq!(
            match_mp4_audio_stream(
                "https://rr1---sn-foo.googlevideo.com/videoplayback?itag=251&mime=audio%2Fwebm"
            ),
            None
        );
        assert_eq!(
            match_mp4_audio_stream(
                "https://rr1---sn-foo.googlevideo.com/videoplayback?itag=18&mime=video%2Fmp4"
            ),
            None
        );
    }

    #[test]
    fn strips_transient_range_params_and_checks_music_origin() {
        let cleaned = strip_range_params(
            "https://rr1.googlevideo.com/videoplayback?itag=140&range=0-65535&rn=1&rbuf=0&clen=1234",
        );
        assert!(!cleaned.contains("range="));
        assert!(!cleaned.contains("rn="));
        assert!(!cleaned.contains("rbuf="));
        assert!(cleaned.contains("itag=140"));
        assert!(cleaned.contains("clen=1234"));

        assert!(is_music_origin("https://music.youtube.com/"));
        assert!(!is_music_origin("https://accounts.google.com/ServiceLogin"));

        assert!(should_intercept_signin_document("https://music.youtube.com/"));
        assert!(should_intercept_signin_document("https://music.youtube.com/?source=pwa"));
        assert!(!should_intercept_signin_document("https://music.youtube.com/CheckCookie?continue=x"));
        assert!(!should_intercept_signin_document("https://accounts.google.com/ServiceLogin"));

        assert!(is_post_login_interstitial("https://gds.google.com/web/homeaddress"));
        assert!(is_post_login_interstitial("https://myaccount.google.com/interstitials/something"));
        assert!(is_post_login_interstitial("https://accounts.google.com/interstitials/birthday"));
        assert!(!is_post_login_interstitial("https://accounts.google.com/ServiceLogin"));
        assert!(!is_post_login_interstitial("https://accounts.google.com/v3/signin/challenge/pwd"));
    }
}
