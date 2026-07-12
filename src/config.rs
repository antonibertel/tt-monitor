//! Configuration: loaded from / persisted to a TOML file in the OS config
//! directory, with sane defaults if absent or unreadable.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Top level application configuration, serialized as TOML.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// How often to poll hardware telemetry, in milliseconds.
    pub poll_interval_ms: u64,
    /// How much history to keep for the sparkline charts, in seconds.
    pub history_seconds: u64,
    /// Temperature warning threshold in degrees Celsius (absolute, not relative to limit).
    pub temp_warning_c: f64,
    /// Temperature critical threshold in degrees Celsius.
    pub temp_critical_c: f64,
    /// Power warning threshold as a fraction of `tdp_limit` (0.0-1.0+).
    pub power_warning_fraction: f64,
    /// Power critical threshold as a fraction of `tdp_limit`.
    pub power_critical_fraction: f64,
    /// Keep the widget pinned above other windows (layer-shell "top" layer).
    pub always_on_top: bool,
    /// UI theme.
    pub theme: Theme,
    /// Corner of the screen the widget is anchored to.
    pub anchor: Anchor,
    /// Last window size, restored on next launch. Position can't be
    /// persisted the same way - GTK4 has no API for a client to read or set
    /// its own toplevel position under Wayland.
    pub window_width: i32,
    pub window_height: i32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Anchor {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            poll_interval_ms: 1000,
            history_seconds: 180,
            temp_warning_c: 75.0,
            temp_critical_c: 95.0,
            power_warning_fraction: 0.85,
            power_critical_fraction: 1.0,
            always_on_top: true,
            theme: Theme::Light,
            anchor: Anchor::TopRight,
            window_width: 320,
            window_height: 600,
        }
    }
}

impl Config {
    /// Directory used to store the config file: `<config_dir>/tt-monitor/`.
    fn config_dir() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("tt-monitor"))
    }

    /// Full path to the config file.
    pub fn config_path() -> Option<PathBuf> {
        Self::config_dir().map(|d| d.join("config.toml"))
    }

    /// Load configuration from disk, falling back to defaults if the file is
    /// missing, unreadable, or malformed. Never panics or errors out - a
    /// broken config must not prevent the app from starting.
    pub fn load() -> Self {
        Self::try_load().unwrap_or_default()
    }

    fn try_load() -> Option<Self> {
        let path = Self::config_path()?;
        let text = std::fs::read_to_string(path).ok()?;
        toml::from_str(&text).ok()
    }

    /// Persist configuration to disk, creating the config directory if
    /// needed.
    pub fn save(&self) -> anyhow::Result<()> {
        let dir = Self::config_dir().ok_or_else(|| anyhow::anyhow!("no config dir available"))?;
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("config.toml");
        let text = toml::to_string_pretty(self)?;
        std::fs::write(path, text)?;
        Ok(())
    }

    /// Sanitize values loaded from a potentially hand-edited file (or typed
    /// into the settings panel) so the UI never divides by zero, displays a
    /// degenerate chart, or ends up with a critical threshold below its
    /// warning threshold. Mirrors the min/max each settings-panel spin
    /// button already enforces, as a second line of defense.
    pub fn sanitized(mut self) -> Self {
        self.poll_interval_ms = self.poll_interval_ms.clamp(50, 5000);
        self.history_seconds = self.history_seconds.clamp(10, 600);
        self.temp_warning_c = self.temp_warning_c.clamp(30.0, 130.0);
        self.temp_critical_c = self.temp_critical_c.clamp(30.0, 130.0).max(self.temp_warning_c);
        self.power_warning_fraction = self.power_warning_fraction.clamp(0.1, 1.5);
        self.power_critical_fraction = self
            .power_critical_fraction
            .clamp(0.1, 2.0)
            .max(self.power_warning_fraction);
        self.window_width = self.window_width.clamp(200, 4000);
        self.window_height = self.window_height.clamp(150, 4000);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_sane() {
        let cfg = Config::default();
        assert!(cfg.poll_interval_ms > 0);
        assert!(cfg.history_seconds > 0);
        assert!(cfg.temp_critical_c > cfg.temp_warning_c);
        assert!(cfg.power_critical_fraction >= cfg.power_warning_fraction);
    }

    #[test]
    fn round_trips_through_toml() {
        let cfg = Config::default();
        let text = toml::to_string_pretty(&cfg).expect("serialize");
        let parsed: Config = toml::from_str(&text).expect("deserialize");
        assert_eq!(cfg, parsed);
    }

    #[test]
    fn malformed_toml_falls_back_via_sanitize() {
        let bad = "poll_interval_ms = 0\nhistory_seconds = 0\npower_warning_fraction = -1.0\npower_critical_fraction = 0.0\n";
        let parsed: Config = toml::from_str(bad).expect("parses partial, defaults fill rest");
        let sanitized = parsed.sanitized();
        assert!(sanitized.poll_interval_ms >= 50);
        assert!(sanitized.history_seconds >= 5);
        assert!(sanitized.power_warning_fraction > 0.0);
        assert!(sanitized.power_critical_fraction > 0.0);
    }

    #[test]
    fn config_path_is_under_tt_monitor_dir() {
        if let Some(path) = Config::config_path() {
            assert!(path.ends_with("tt-monitor/config.toml"));
        }
    }
}
