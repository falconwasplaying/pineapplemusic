# pineapplemusic

YouTube Music, rewritten in native Rust using **GPUI** (`gpui`) instead of Electron/WebView, inspired by [Pear Desktop](https://github.com/pear-devs/pear-desktop).

## Workspace Architecture

- `crates/pm-core` — Shared domain models (`Track`, `QueueState`, `Lyrics`, `PlaybackSnapshot`), persisted JSON `AppConfig`, and modular async `Plugin` / `PluginHost` lifecycle registry.
- `crates/pm-ytm` — Asynchronous YouTube Music InnerTube backend (`innertube-rs`) for Home, Explore, Search, Albums, Artists, Playlists, Radio queues, Lyrics, OAuth2/cookie auth, and direct audio stream resolution.
- `crates/pm-audio` — Native `rodio` + `symphonia` playback engine with a progressive seekable HTTP stream buffer, lock-free 10-band biquad Equalizer, soft-knee Compressor, Skip Silences, crossfade fade-in, and 16-band Goertzel spectrum visualizer.
- `crates/pm-plugins` — Built-in Pear-inspired toggleable plugins:
  - **SponsorBlock** (`sponsorblock`): skips intro, outro, sponsor, and non-music segments.
  - **OS Media Controls** (`media_controls`): Windows SMTC / Linux MPRIS / macOS media keys via `souvlaki`.
  - **Synced Lyrics** (`lyrics`): LRCLIB time-synced LRC parser with YouTube Music fallback.
  - **Discord Rich Presence** (`discord_rpc`): local Discord IPC Listening status.
  - **Offline Downloader** (`downloader`): saves tracks locally and plays cached files offline.
  - **ListenBrainz Scrobbler** (`scrobbler`): submits completed listens when configured.
- `crates/pm-app` — Native GPU-accelerated desktop UI built with GPUI (`pineapplemusic` binary).

## Building & Running

```powershell
cargo test --workspace
cargo run -p pm-app
```

> On Windows, building requires the MSVC C++ Build Tools and Windows 10/11 SDK alongside a DirectX 11-capable GPU.

## Keyboard Shortcuts

- `Ctrl+F` / `Cmd+F` — Focus search bar
- `Space` — Play / Pause (when text field is not focused)
- `Ctrl+Left` / `Ctrl+Right` — Previous / Next track
- `Ctrl+M` — Toggle mute
- `Ctrl+Q` / `Cmd+Q` — Quit
