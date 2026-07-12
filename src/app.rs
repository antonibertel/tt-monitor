//! Top-level application state: owns configuration, the background poller,
//! and per-chip history buffers. Plain data, no GTK dependency - the `ui`
//! module reads it to render and writes back through `apply_settings`.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::config::Config;
use crate::poller::Poller;
use crate::telemetry::{ChipSnapshot, History, TelemetryError};

/// Rolling history buffers for one chip's charted metrics.
pub struct ChipHistory {
    pub temperature: History,
    pub power: History,
    pub aiclk: History,
    pub load: History,
}

impl ChipHistory {
    fn new(retention: Duration) -> Self {
        Self {
            temperature: History::new(retention),
            power: History::new(retention),
            aiclk: History::new(retention),
            load: History::new(retention),
        }
    }

    fn set_retention(&mut self, retention: Duration) {
        self.temperature.set_retention(retention);
        self.power.set_retention(retention);
        self.aiclk.set_retention(retention);
        self.load.set_retention(retention);
    }

    fn record(&mut self, snap: &ChipSnapshot) {
        self.temperature.push(snap.asic_temperature_c);
        self.power.push(snap.power_w);
        self.aiclk.push(snap.aiclk_mhz as f64);
        // "Load" proxy: how close to the clock ceiling we're running, as a
        // percentage. There is no true utilization counter available over
        // this telemetry interface.
        self.load.push(snap.clock_fraction() * 100.0);
    }
}

pub struct AppState {
    pub config: Config,
    poller: Poller,
    rx: crossbeam_channel::Receiver<crate::poller::PollUpdate>,
    pub chips: BTreeMap<usize, ChipSnapshot>,
    pub histories: BTreeMap<usize, ChipHistory>,
    pub last_errors: Vec<TelemetryError>,
    pub show_settings: bool,
    pub last_poll_at: Option<std::time::Instant>,
}

impl AppState {
    pub fn new() -> Self {
        let config = Config::load().sanitized();
        let (poller, rx) = Poller::spawn(config.poll_interval_ms);

        Self {
            config,
            poller,
            rx,
            chips: BTreeMap::new(),
            histories: BTreeMap::new(),
            last_errors: Vec::new(),
            show_settings: false,
            last_poll_at: None,
        }
    }

    fn retention(&self) -> Duration {
        Duration::from_secs(self.config.history_seconds)
    }

    /// Drain any pending updates from the background poller. Returns `true`
    /// if anything changed (so the UI knows whether a redraw is worthwhile).
    pub fn drain_updates(&mut self) -> bool {
        let mut got_update = false;
        while let Ok(update) = self.rx.try_recv() {
            got_update = true;
            self.last_errors = update.errors;
            let retention = self.retention();
            for snap in update.chips {
                let hist = self
                    .histories
                    .entry(snap.index)
                    .or_insert_with(|| ChipHistory::new(retention));
                hist.record(&snap);
                self.chips.insert(snap.index, snap);
            }
        }
        if got_update {
            self.last_poll_at = Some(std::time::Instant::now());
        }
        got_update
    }

    /// Sanitize and apply the current `config`: persist to disk, push the
    /// new poll interval to the background thread, and resize history
    /// buffers. Called immediately after every settings-panel edit.
    pub fn apply_settings(&mut self) {
        self.config = self.config.clone().sanitized();

        self.poller.set_interval_ms(self.config.poll_interval_ms);

        let retention = self.retention();
        for hist in self.histories.values_mut() {
            hist.set_retention(retention);
        }

        if let Err(e) = self.config.save() {
            eprintln!("tt-monitor: failed to save config: {e:#}");
        }
    }
}
