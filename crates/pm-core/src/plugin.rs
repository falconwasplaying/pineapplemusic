//! Modular plugin architecture modeled after Pear Desktop's `src/plugins/` ecosystem.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{RwLock, mpsc};
use tracing::warn;

use crate::config::{AppConfig, PluginEntryConfig};
use crate::model::{Lyrics, PlaybackStatus, Track};

/// Broad feature category shown in the Plugins settings view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginCategory {
    Playback,
    Audio,
    Integration,
    Content,
    Appearance,
}

impl PluginCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Playback => "Playback",
            Self::Audio => "Audio",
            Self::Integration => "Integrations",
            Self::Content => "Content & Lyrics",
            Self::Appearance => "Appearance",
        }
    }
}

/// Static descriptor for a registered plugin.
#[derive(Debug, Clone)]
pub struct PluginMetadata {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub category: PluginCategory,
    pub default_enabled: bool,
}

/// Events broadcast from the player host to active plugins.
#[derive(Debug, Clone)]
pub enum PluginEvent {
    AppStarted,
    TrackChanged(Track),
    PlaybackChanged(PlaybackStatus),
    PositionTick {
        position: Duration,
        duration: Option<Duration>,
    },
    ConfigUpdated(PluginEntryConfig),
}

/// Commands that a plugin may emit back to the player host.
#[derive(Debug, Clone)]
pub enum PluginCommand {
    SeekTo(Duration),
    SkipTrack,
    TogglePlayPause,
    NextTrack,
    PrevTrack,
    UpdateLyrics { video_id: String, lyrics: Lyrics },
    Notify { title: String, body: String },
}

/// Runtime context provided to plugins during lifecycle callbacks.
#[derive(Clone)]
pub struct PluginContext {
    command_tx: mpsc::UnboundedSender<PluginCommand>,
    config: PluginEntryConfig,
}

impl PluginContext {
    pub fn new(
        command_tx: mpsc::UnboundedSender<PluginCommand>,
        config: PluginEntryConfig,
    ) -> Self {
        Self { command_tx, config }
    }

    pub fn config(&self) -> &PluginEntryConfig {
        &self.config
    }

    pub fn send_command(&self, command: PluginCommand) {
        if self.command_tx.send(command).is_err() {
            warn!("plugin command channel closed");
        }
    }
}

/// Trait implemented by every built-in or future plugin module.
#[async_trait]
pub trait Plugin: Send + Sync {
    fn metadata(&self) -> PluginMetadata;

    async fn on_load(&self, _ctx: &PluginContext) {}

    async fn on_event(&self, _event: &PluginEvent, _ctx: &PluginContext) {}

    async fn on_unload(&self) {}
}

struct RegisteredPlugin {
    plugin: Arc<dyn Plugin>,
    enabled: bool,
    config: PluginEntryConfig,
}

/// Coordinates plugin registration, runtime toggling, and event dispatch.
pub struct PluginHost {
    plugins: RwLock<Vec<RegisteredPlugin>>,
    command_tx: mpsc::UnboundedSender<PluginCommand>,
}

impl PluginHost {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<PluginCommand>) {
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        (
            Self {
                plugins: RwLock::new(Vec::new()),
                command_tx,
            },
            command_rx,
        )
    }

    /// Registers a plugin using its configured state in `app_config`, invoking `on_load` if enabled.
    pub async fn register(&self, plugin: Arc<dyn Plugin>, app_config: &AppConfig) {
        let meta = plugin.metadata();
        let entry = app_config
            .plugins
            .get(meta.id)
            .cloned()
            .unwrap_or_else(|| PluginEntryConfig {
                enabled: meta.default_enabled,
                settings: serde_json::Value::Object(Default::default()),
            });
        let enabled = entry.enabled;

        if enabled {
            let ctx = PluginContext::new(self.command_tx.clone(), entry.clone());
            plugin.on_load(&ctx).await;
        }

        let mut guard = self.plugins.write().await;
        guard.push(RegisteredPlugin {
            plugin,
            enabled,
            config: entry,
        });
    }

    /// Enables or disables a plugin at runtime and triggers `on_load` / `on_unload`.
    pub async fn set_enabled(&self, id: &str, enabled: bool) -> bool {
        let mut target: Option<(Arc<dyn Plugin>, PluginEntryConfig, bool)> = None;
        {
            let mut guard = self.plugins.write().await;
            for entry in guard.iter_mut() {
                if entry.plugin.metadata().id == id {
                    if entry.enabled == enabled {
                        return true;
                    }
                    entry.enabled = enabled;
                    entry.config.enabled = enabled;
                    target = Some((entry.plugin.clone(), entry.config.clone(), enabled));
                    break;
                }
            }
        }

        let Some((plugin, config, now_enabled)) = target else {
            return false;
        };

        if now_enabled {
            let ctx = PluginContext::new(self.command_tx.clone(), config);
            plugin.on_load(&ctx).await;
        } else {
            plugin.on_unload().await;
        }
        true
    }

    /// Broadcasts an event to all currently enabled plugins.
    pub async fn dispatch(&self, event: &PluginEvent) {
        let active: Vec<(Arc<dyn Plugin>, PluginEntryConfig)> = {
            let guard = self.plugins.read().await;
            guard
                .iter()
                .filter(|entry| entry.enabled)
                .map(|entry| (entry.plugin.clone(), entry.config.clone()))
                .collect()
        };

        for (plugin, config) in active {
            let ctx = PluginContext::new(self.command_tx.clone(), config);
            plugin.on_event(event, &ctx).await;
        }
    }

    /// Returns metadata and current enabled state for UI settings lists.
    pub async fn snapshot(&self) -> Vec<(PluginMetadata, bool)> {
        let guard = self.plugins.read().await;
        guard
            .iter()
            .map(|entry| (entry.plugin.metadata(), entry.enabled))
            .collect()
    }

    /// Returns a map of plugin ID -> enabled flag for quick lookups.
    pub async fn enabled_map(&self) -> HashMap<String, bool> {
        let guard = self.plugins.read().await;
        guard
            .iter()
            .map(|entry| (entry.plugin.metadata().id.to_owned(), entry.enabled))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct CounterPlugin {
        id: &'static str,
        default_enabled: bool,
        loads: AtomicUsize,
        unloads: AtomicUsize,
        events: AtomicUsize,
    }

    impl CounterPlugin {
        fn new(id: &'static str, default_enabled: bool) -> Arc<Self> {
            Arc::new(Self {
                id,
                default_enabled,
                loads: AtomicUsize::new(0),
                unloads: AtomicUsize::new(0),
                events: AtomicUsize::new(0),
            })
        }
    }

    #[async_trait]
    impl Plugin for CounterPlugin {
        fn metadata(&self) -> PluginMetadata {
            PluginMetadata {
                id: self.id,
                name: "Counter",
                description: "Test plugin",
                category: PluginCategory::Playback,
                default_enabled: self.default_enabled,
            }
        }

        async fn on_load(&self, _ctx: &PluginContext) {
            self.loads.fetch_add(1, Ordering::SeqCst);
        }

        async fn on_event(&self, _event: &PluginEvent, ctx: &PluginContext) {
            self.events.fetch_add(1, Ordering::SeqCst);
            ctx.send_command(PluginCommand::SkipTrack);
        }

        async fn on_unload(&self) {
            self.unloads.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn host_dispatches_only_to_enabled_plugins_and_supports_toggling() {
        let (host, mut rx) = PluginHost::new();
        let cfg = AppConfig::default();
        let p = CounterPlugin::new("counter_test", false);

        host.register(p.clone(), &cfg).await;
        assert_eq!(p.loads.load(Ordering::SeqCst), 0);

        host.dispatch(&PluginEvent::AppStarted).await;
        assert_eq!(p.events.load(Ordering::SeqCst), 0);

        assert!(host.set_enabled("counter_test", true).await);
        assert_eq!(p.loads.load(Ordering::SeqCst), 1);

        host.dispatch(&PluginEvent::AppStarted).await;
        assert_eq!(p.events.load(Ordering::SeqCst), 1);
        assert!(matches!(rx.try_recv(), Ok(PluginCommand::SkipTrack)));

        assert!(host.set_enabled("counter_test", false).await);
        assert_eq!(p.unloads.load(Ordering::SeqCst), 1);
    }
}
