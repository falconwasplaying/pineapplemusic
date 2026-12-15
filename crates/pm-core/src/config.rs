//! Persistent application, audio DSP, theme, and plugin configuration.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Standard 10-band ISO equalizer center frequencies (Hz), matching Pear Desktop's equalizer range.
pub const EQ_BAND_FREQUENCIES_HZ: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

/// Errors raised while loading or saving [`AppConfig`].
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read configuration at {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to write configuration at {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to parse configuration JSON: {0}")]
    Json(#[from] serde_json::Error),
}

/// Preferred audio quality tier when selecting YouTube Music streams.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioQuality {
    #[default]
    High,
    Medium,
    Low,
}

/// Audio engine and DSP settings (volume, equalizer, compressor, crossfade, silence skip).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    pub volume: f32,
    pub muted: bool,
    pub preferred_quality: AudioQuality,
    pub eq_enabled: bool,
    /// Per-band gain in decibels (`-12.0..=+12.0`) aligned with [`EQ_BAND_FREQUENCIES_HZ`].
    pub eq_gains_db: [f32; 10],
    pub compressor_enabled: bool,
    pub crossfade_ms: u32,
    pub skip_silences: bool,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            volume: 0.85,
            muted: false,
            preferred_quality: AudioQuality::High,
            eq_enabled: false,
            eq_gains_db: [0.0; 10],
            compressor_enabled: false,
            crossfade_ms: 0,
            skip_silences: false,
        }
    }
}

/// Visual theme configuration inspired by Pear Desktop's built-in and dynamic themes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    pub preset: String,
    pub dynamic_album_accent: bool,
    pub custom_accent_hex: Option<String>,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            preset: "YouTube Music".to_owned(),
            dynamic_album_accent: true,
            custom_accent_hex: None,
        }
    }
}

/// Per-plugin enabled toggle and arbitrary JSON settings payload.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginEntryConfig {
    pub enabled: bool,
    pub settings: serde_json::Value,
}

/// Persisted desktop window geometry and maximized state across restarts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowConfig {
    /// Last non-maximized window X origin in logical screen coordinates (`None` = center).
    pub x: Option<f32>,
    /// Last non-maximized window Y origin in logical screen coordinates (`None` = center).
    pub y: Option<f32>,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            width: 1180.0,
            height: 760.0,
            maximized: false,
        }
    }
}

impl WindowConfig {
    /// Returns sane minimum-enforced logical window dimensions (`>= 640x480`).
    pub fn clamped_size(&self) -> (f32, f32) {
        (self.width.max(640.0), self.height.max(480.0))
    }
}

/// Top-level persisted application configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub audio: AudioConfig,
    pub theme: ThemeConfig,
    pub window: WindowConfig,
    pub downloads_dir: Option<PathBuf>,
    pub plugins: BTreeMap<String, PluginEntryConfig>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let mut plugins = BTreeMap::new();
        for (id, enabled) in [
            ("sponsorblock", true),
            ("media_controls", true),
            ("lyrics", true),
            ("discord_rpc", false),
            ("downloader", true),
            ("scrobbler", false),
        ] {
            plugins.insert(
                id.to_owned(),
                PluginEntryConfig {
                    enabled,
                    settings: serde_json::Value::Object(Default::default()),
                },
            );
        }
        Self {
            audio: AudioConfig::default(),
            theme: ThemeConfig::default(),
            window: WindowConfig::default(),
            downloads_dir: None,
            plugins,
        }
    }
}

impl AppConfig {
    /// Resolves the platform-native directory for storing `pineapplemusic` configuration.
    pub fn default_config_dir() -> PathBuf {
        if let Some(dir) = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("XDG_CONFIG_HOME"))
        {
            return PathBuf::from(dir).join("pineapplemusic");
        }
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            return PathBuf::from(home).join(".config").join("pineapplemusic");
        }
        PathBuf::from(".pineapplemusic")
    }

    /// Resolves the default configuration file path (`config.json`).
    pub fn default_config_path() -> PathBuf {
        Self::default_config_dir().join("config.json")
    }

    /// Resolves the active downloads folder, falling back to `<config_dir>/downloads`.
    pub fn resolved_downloads_dir(&self) -> PathBuf {
        self.downloads_dir
            .clone()
            .unwrap_or_else(|| Self::default_config_dir().join("downloads"))
    }

    /// Loads config from `path`, returning defaults when the file does not exist yet.
    pub fn load_or_default(path: &Path) -> Result<Self, ConfigError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(serde_json::from_str(&raw)?)
    }

    /// Saves config atomically-friendly as pretty JSON, creating parent directories if needed.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| ConfigError::Write {
                path: path.to_path_buf(),
                source,
            })?;
        }
        let serialized = serde_json::to_string_pretty(self)?;
        std::fs::write(path, serialized).map_err(|source| ConfigError::Write {
            path: path.to_path_buf(),
            source,
        })
    }

    /// Returns whether a plugin is enabled (falling back to `default_enabled` if unconfigured).
    pub fn is_plugin_enabled(&self, id: &str, default_enabled: bool) -> bool {
        self.plugins
            .get(id)
            .map(|entry| entry.enabled)
            .unwrap_or(default_enabled)
    }

    /// Updates a plugin's enabled flag, creating its entry if absent.
    pub fn set_plugin_enabled(&mut self, id: &str, enabled: bool) {
        self.plugins
            .entry(id.to_owned())
            .or_default()
            .enabled = enabled;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trips_through_json_file() {
        let mut dir = std::env::temp_dir();
        dir.push(format!("pm_core_cfg_test_{}", std::process::id()));
        let path = dir.join("config.json");

        let mut cfg = AppConfig::default();
        cfg.audio.volume = 0.42;
        cfg.audio.eq_enabled = true;
        cfg.audio.eq_gains_db[0] = 4.5;
        cfg.window = WindowConfig {
            x: Some(120.0),
            y: Some(64.0),
            width: 1280.0,
            height: 800.0,
            maximized: true,
        };
        cfg.set_plugin_enabled("discord_rpc", true);

        cfg.save(&path).expect("save should succeed");
        let loaded = AppConfig::load_or_default(&path).expect("load should succeed");
        assert_eq!(loaded, cfg);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
