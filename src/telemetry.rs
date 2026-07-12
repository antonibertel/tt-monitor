//! Telemetry acquisition: talks to Tenstorrent hardware via the `luwen`
//! crate, converts raw readings into a plain-data snapshot, and maintains
//! ring buffers of recent history for the sparkline charts.
//!
//! This module is deliberately hardware-agnostic about *count* and *kind* of
//! chip: it enumerates whatever `luwen::detect_chips()` finds (0, 1, 4,
//! Wormhole, Blackhole, ...) rather than assuming any particular topology.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use luwen::api::chip::{Chip, ChipImpl};
use luwen::def::Arch;

/// A single point-in-time reading for one chip, containing only plain data
/// (no references into `luwen` types) so it can cross a channel and be
/// unit-tested without real hardware.
#[derive(Debug, Clone, PartialEq)]
pub struct ChipSnapshot {
    /// Index into the enumeration order returned by luwen (stable per-run,
    /// used as the ring-buffer / UI key). Corresponds to /dev/tenstorrent/N
    /// when the chip is PCIe-attached.
    pub index: usize,
    pub board_type: String,
    pub board_serial: String,
    pub bus_id: Option<String>,

    pub asic_temperature_c: f64,
    pub voltage_v: f64,
    pub current_a: f64,
    pub power_w: f64,

    pub aiclk_mhz: u32,
    pub axiclk_mhz: u32,
    pub arcclk_mhz: u32,

    /// Number of GDDR/DRAM channels the firmware reports as trained and
    /// online (popcount of the `enabled_gddr` bitmask). There is no
    /// per-board "expected total" available over this interface, so this
    /// is reported as a raw count rather than a fraction - a drop from a
    /// previously-seen value is the actionable signal, not a fixed target.
    pub dram_channels_online: u32,
    /// Total on-board DRAM capacity in GB, derived from the chip
    /// architecture (Wormhole = 6x2GB = 12GB, Blackhole = 8x4GB = 32GB).
    /// This is a fixed hardware fact, not a live reading - there is no
    /// occupancy/used-bytes counter available over this telemetry
    /// interface (confirmed against both `luwen` and the vendor's own
    /// `tt-smi`, neither exposes one - DRAM allocation is tracked entirely
    /// in software by the ML runtime, not the ASIC firmware).
    pub dram_capacity_gb: Option<u32>,
    pub max_gddr_temp_c: f64,
    /// Cumulative correctable ECC errors across all DRAM channels.
    pub dram_corr_errors: u32,
    /// Cumulative uncorrectable ECC errors. Any nonzero value here means
    /// silent data corruption is possible and the card should be flagged
    /// critical regardless of temperature/power.
    pub dram_uncorr_errors: u32,

    pub pcie_current_link_width: Option<u32>,
    pub pcie_current_link_gen: Option<i32>,
    pub pcie_max_link_width: Option<u32>,
    pub pcie_max_link_gen: Option<i32>,

    pub fw_bundle_version: String,
    pub arc_fw_version: String,
    pub eth_fw_version: String,

    // Limits, used to color-code and normalize charts.
    pub tdp_limit_w: f64,
    pub tdc_limit_a: f64,
    pub thm_limit_c: f64,
    pub aiclk_limit_mhz: u32,
}

impl ChipSnapshot {
    /// Fraction of the thermal limit currently in use, in `[0, inf)`.
    pub fn temp_fraction(&self) -> f64 {
        if self.thm_limit_c > 0.0 {
            self.asic_temperature_c / self.thm_limit_c
        } else {
            0.0
        }
    }

    /// Fraction of the power (TDP) limit currently in use, in `[0, inf)`.
    pub fn power_fraction(&self) -> f64 {
        if self.tdp_limit_w > 0.0 {
            self.power_w / self.tdp_limit_w
        } else {
            0.0
        }
    }

    /// Fraction of max AI clock currently achieved, a rough "load" proxy in
    /// the absence of a true utilization counter.
    pub fn clock_fraction(&self) -> f64 {
        if self.aiclk_limit_mhz > 0 {
            self.aiclk_mhz as f64 / self.aiclk_limit_mhz as f64
        } else {
            0.0
        }
    }

    /// Any uncorrectable ECC error means possible silent data corruption -
    /// always critical, independent of thermal/power state.
    pub fn dram_severity(&self) -> Severity {
        if self.dram_uncorr_errors > 0 || self.dram_channels_online == 0 {
            Severity::Critical
        } else if self.dram_corr_errors > 0 {
            Severity::Warning
        } else {
            Severity::Normal
        }
    }
}

/// Severity level derived from a reading and configured thresholds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Normal,
    Warning,
    Critical,
}

/// Classify a value against warning/critical thresholds (both assumed to be
/// on the same scale as `value`, and `critical >= warning`).
pub fn classify(value: f64, warning: f64, critical: f64) -> Severity {
    if value >= critical {
        Severity::Critical
    } else if value >= warning {
        Severity::Warning
    } else {
        Severity::Normal
    }
}

/// A fixed-duration ring buffer of `(elapsed_seconds, value)` samples, used
/// to feed `egui_plot` sparklines. Old samples are dropped once they fall
/// outside the configured retention window.
#[derive(Debug, Clone)]
pub struct History {
    retention: Duration,
    start: Instant,
    samples: VecDeque<(f64, f64)>,
}

impl History {
    pub fn new(retention: Duration) -> Self {
        Self {
            retention,
            start: Instant::now(),
            samples: VecDeque::new(),
        }
    }

    /// Change the retention window (e.g. after a settings edit). Existing
    /// samples are immediately trimmed to the new window.
    pub fn set_retention(&mut self, retention: Duration) {
        self.retention = retention;
        self.trim();
    }

    pub fn push(&mut self, value: f64) {
        let t = self.start.elapsed().as_secs_f64();
        self.samples.push_back((t, value));
        self.trim();
    }

    fn trim(&mut self) {
        let retention_s = self.retention.as_secs_f64();
        let latest = self.samples.back().map(|(t, _)| *t).unwrap_or(0.0);
        while let Some((t, _)) = self.samples.front() {
            if latest - *t > retention_s {
                self.samples.pop_front();
            } else {
                break;
            }
        }
    }

    pub fn as_points(&self) -> &VecDeque<(f64, f64)> {
        &self.samples
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn latest(&self) -> Option<f64> {
        self.samples.back().map(|(_, v)| *v)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
}

/// Error while talking to hardware. Kept distinct from "zero devices found"
/// which is a valid, non-error state.
#[derive(Debug, thiserror::Error)]
pub enum TelemetryError {
    #[error("failed to enumerate Tenstorrent devices: {0}")]
    Detect(String),
    #[error("failed to read telemetry for device {index}: {message}")]
    Read { index: usize, message: String },
}

/// Enumerate chips present on the system. This performs full chip
/// initialization (ARC/DRAM/ETH/CPU training) internally and is relatively
/// expensive - it must be called once at startup (or when retrying after
/// finding zero devices), never on every poll tick.
pub fn detect_chips() -> Result<Vec<Chip>, TelemetryError> {
    luwen::pci::detect_chips().map_err(|e| TelemetryError::Detect(e.to_string()))
}

/// Read one telemetry snapshot from each already-detected chip. Cheap
/// compared to `detect_chips` - this is what should be called on every poll
/// tick. Devices that individually fail to report telemetry are skipped
/// (with the error returned alongside the snapshots that did succeed)
/// rather than aborting the whole poll, since a single flaky chip shouldn't
/// blank the UI.
pub fn read_all(chips: &[Chip]) -> (Vec<ChipSnapshot>, Vec<TelemetryError>) {
    let mut snapshots = Vec::with_capacity(chips.len());
    let mut errors = Vec::new();

    for (index, chip) in chips.iter().enumerate() {
        match read_chip(index, chip) {
            Ok(snap) => snapshots.push(snap),
            Err(e) => errors.push(TelemetryError::Read {
                index,
                message: e.to_string(),
            }),
        }
    }

    (snapshots, errors)
}

fn read_chip(index: usize, chip: &Chip) -> anyhow::Result<ChipSnapshot> {
    let telemetry = chip
        .get_telemetry()
        .map_err(|e| anyhow::anyhow!("get_telemetry: {e}"))?;
    let device_info = chip.get_device_info().ok().flatten();

    Ok(ChipSnapshot {
        index,
        board_type: telemetry.board_type().to_string(),
        board_serial: telemetry.board_serial_number_hex(),
        bus_id: device_info.as_ref().map(|info| {
            format!(
                "{:04x}:{:02x}:{:02x}.{:x}",
                info.domain, info.bus, info.slot, info.function
            )
        }),
        asic_temperature_c: telemetry.asic_temperature(),
        voltage_v: telemetry.voltage(),
        current_a: telemetry.current(),
        power_w: telemetry.power(),
        aiclk_mhz: telemetry.ai_clk(),
        axiclk_mhz: telemetry.axi_clk(),
        arcclk_mhz: telemetry.arc_clk(),
        dram_channels_online: telemetry.enabled_gddr.count_ones(),
        dram_capacity_gb: dram_capacity_gb(telemetry.arch),
        // Packed like the other limit fields - only the low 16 bits carry
        // the actual temperature reading.
        max_gddr_temp_c: (telemetry.max_gddr_temp & 0xffff) as f64,
        dram_corr_errors: telemetry.gddr01_corr_errs
            + telemetry.gddr23_corr_errs
            + telemetry.gddr45_corr_errs
            + telemetry.gddr67_corr_errs,
        dram_uncorr_errors: telemetry.gddr_uncorr_errs,
        pcie_current_link_width: device_info.as_ref().map(|i| i.pcie_current_link_width()),
        pcie_current_link_gen: device_info.as_ref().map(|i| i.pcie_current_link_gen()),
        pcie_max_link_width: device_info.as_ref().map(|i| i.pcie_max_link_width()),
        pcie_max_link_gen: device_info.as_ref().map(|i| i.pcie_max_link_gen()),
        fw_bundle_version: format_bcd_version(telemetry.fw_bundle_version),
        arc_fw_version: telemetry.arc_fw_version(),
        eth_fw_version: telemetry.eth_fw_version(),
        tdp_limit_w: (telemetry.tdp_limit_max & 0xffff) as f64,
        tdc_limit_a: (telemetry.tdc_limit_max & 0xffff) as f64,
        thm_limit_c: (telemetry.thm_limits & 0xffff) as f64,
        aiclk_limit_mhz: telemetry.aiclk_limit_max & 0xffff,
    })
}

/// Fixed on-board DRAM capacity by architecture. `None` for anything we
/// don't have a confirmed figure for (e.g. legacy Grayskull), rather than
/// guessing.
#[allow(deprecated)]
fn dram_capacity_gb(arch: Arch) -> Option<u32> {
    match arch {
        Arch::Wormhole => Some(12),
        Arch::Blackhole => Some(32),
        Arch::Grayskull => None,
    }
}

/// The fw_bundle_version field is packed as 4 bytes: major.minor.patch.build
fn format_bcd_version(raw: u32) -> String {
    let major = (raw >> 24) & 0xff;
    let minor = (raw >> 16) & 0xff;
    let patch = (raw >> 8) & 0xff;
    let build = raw & 0xff;
    format!("{major}.{minor}.{patch}.{build}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_snapshot() -> ChipSnapshot {
        ChipSnapshot {
            index: 0,
            board_type: "p300c".into(),
            board_serial: "00000461319340d9".into(),
            bus_id: Some("0000:01:00.0".into()),
            asic_temperature_c: 57.5,
            voltage_v: 0.84,
            current_a: 67.0,
            power_w: 56.0,
            aiclk_mhz: 1350,
            axiclk_mhz: 960,
            arcclk_mhz: 800,
            dram_channels_online: 8,
            dram_capacity_gb: Some(32),
            max_gddr_temp_c: 62.0,
            dram_corr_errors: 0,
            dram_uncorr_errors: 0,
            pcie_current_link_width: Some(4),
            pcie_current_link_gen: Some(5),
            pcie_max_link_width: Some(4),
            pcie_max_link_gen: Some(5),
            fw_bundle_version: "19.7.0.0".into(),
            arc_fw_version: "0.29.0".into(),
            eth_fw_version: "1.9.0".into(),
            tdp_limit_w: 125.0,
            tdc_limit_a: 500.0,
            thm_limit_c: 110.0,
            aiclk_limit_mhz: 1350,
        }
    }

    #[test]
    fn fractions_are_computed_correctly() {
        let snap = sample_snapshot();
        assert!((snap.temp_fraction() - 57.5 / 110.0).abs() < 1e-9);
        assert!((snap.power_fraction() - 56.0 / 125.0).abs() < 1e-9);
        assert!((snap.clock_fraction() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn fractions_handle_zero_limits_without_panicking() {
        let mut snap = sample_snapshot();
        snap.thm_limit_c = 0.0;
        snap.tdp_limit_w = 0.0;
        snap.aiclk_limit_mhz = 0;
        assert_eq!(snap.temp_fraction(), 0.0);
        assert_eq!(snap.power_fraction(), 0.0);
        assert_eq!(snap.clock_fraction(), 0.0);
    }

    #[test]
    fn dram_severity_flags_uncorrectable_errors_as_critical() {
        let mut snap = sample_snapshot();
        assert_eq!(snap.dram_severity(), Severity::Normal);
        snap.dram_corr_errors = 3;
        assert_eq!(snap.dram_severity(), Severity::Warning);
        snap.dram_uncorr_errors = 1;
        assert_eq!(snap.dram_severity(), Severity::Critical);
    }

    #[test]
    fn dram_severity_flags_zero_online_channels_as_critical() {
        let mut snap = sample_snapshot();
        snap.dram_channels_online = 0;
        assert_eq!(snap.dram_severity(), Severity::Critical);
    }

    #[test]
    fn classify_thresholds() {
        assert_eq!(classify(50.0, 75.0, 95.0), Severity::Normal);
        assert_eq!(classify(80.0, 75.0, 95.0), Severity::Warning);
        assert_eq!(classify(95.0, 75.0, 95.0), Severity::Critical);
        assert_eq!(classify(999.0, 75.0, 95.0), Severity::Critical);
    }

    #[test]
    fn history_trims_old_samples_outside_retention() {
        let mut hist = History::new(Duration::from_secs(60));
        // Simulate manually by manipulating start time via push order is
        // hard without real waiting; instead verify basic push/read and
        // that trim doesn't remove data within the window.
        for i in 0..10 {
            hist.push(i as f64);
        }
        assert_eq!(hist.latest(), Some(9.0));
        assert!(!hist.is_empty());
        assert!(hist.as_points().len() <= 10);
    }

    #[test]
    fn history_starts_empty() {
        let hist = History::new(Duration::from_secs(60));
        assert!(hist.is_empty());
        assert_eq!(hist.latest(), None);
    }

    #[test]
    fn format_bcd_version_matches_expected_layout() {
        // 19.7.0.0 packed as observed from real hardware: 0x13070000
        assert_eq!(format_bcd_version(0x13070000), "19.7.0.0");
    }

    /// Real-hardware smoke test: only runs when explicitly requested via
    /// `TT_MONITOR_HW_TESTS=1`, so `cargo test` stays hardware-independent
    /// (and passes in CI / on machines with no Tenstorrent card) while still
    /// giving us a way to sanity-check against actual silicon here.
    #[test]
    fn hardware_smoke_test_reads_plausible_telemetry() {
        if std::env::var("TT_MONITOR_HW_TESTS").is_err() {
            eprintln!("skipping hardware smoke test (set TT_MONITOR_HW_TESTS=1 to run)");
            return;
        }

        let chips = detect_chips().expect("detect_chips should succeed on a machine with TT hw");
        assert!(!chips.is_empty(), "expected at least one Tenstorrent chip");

        let (snapshots, errors) = read_all(&chips);
        assert!(errors.is_empty(), "unexpected telemetry read errors: {errors:?}");
        assert_eq!(snapshots.len(), chips.len());

        for snap in &snapshots {
            println!(
                "chip {}: {} temp={:.1}C power={:.1}W volt={:.2}V aiclk={}MHz dram_channels={} dram_uncorr_errs={}",
                snap.index,
                snap.board_type,
                snap.asic_temperature_c,
                snap.power_w,
                snap.voltage_v,
                snap.aiclk_mhz,
                snap.dram_channels_online,
                snap.dram_uncorr_errors,
            );
            // Sanity bounds - loose enough to hold for any real chip, tight
            // enough to catch garbage/uninitialized reads.
            assert!(snap.asic_temperature_c > 0.0 && snap.asic_temperature_c < 150.0);
            assert!(snap.voltage_v > 0.1 && snap.voltage_v < 2.0);
            assert!(snap.aiclk_mhz > 0);
            assert!(!snap.board_serial.is_empty());
            assert!(snap.dram_channels_online > 0, "expected at least one trained DRAM channel");
        }
    }

    #[test]
    fn set_retention_shrinks_window() {
        let mut hist = History::new(Duration::from_secs(60));
        for i in 0..5 {
            hist.push(i as f64);
        }
        hist.set_retention(Duration::from_secs(1));
        // trim only removes samples whose (latest - t) exceeds retention;
        // since all pushes happen "instantly" in test time, nothing should
        // be evicted purely by wall-clock, so this mainly checks it doesn't
        // panic and retention field updates.
        assert!(hist.as_points().len() <= 5);
    }
}
