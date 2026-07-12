//! Main dashboard: one compact card per detected chip, or a friendly empty
//! state when no Tenstorrent hardware is present.
//!
//! Cards are built once per chip index and cached in a `CardCache` that
//! outlives any single poll tick. Every subsequent tick only updates label
//! text, swaps severity CSS classes, and redraws sparklines in place -
//! nothing is destroyed/recreated (and nothing visibly flickers) unless a
//! chip is actually plugged in or unplugged.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use gtk::prelude::*;

use crate::app::{AppState, ChipHistory};
use crate::telemetry::{classify, ChipSnapshot, Severity};
use crate::ui::style;

const CARD_WIDTH: i32 = 300;
const SPARK_HEIGHT: i32 = 32;

pub type CardCache = Rc<RefCell<BTreeMap<usize, ChipCard>>>;

pub fn new_cache() -> CardCache {
    Rc::new(RefCell::new(BTreeMap::new()))
}

/// One chip's live sparkline state, redrawn via `queue_draw` rather than by
/// recreating the `DrawingArea` or its `set_draw_func` closure.
#[derive(Default, Clone)]
struct SparkState {
    points: Vec<(f64, f64)>,
    color: (f64, f64, f64),
    min_range: f64,
}

struct Metric {
    aux: gtk::Label,
    value: gtk::Label,
    spark_area: gtk::DrawingArea,
    spark_state: Rc<RefCell<SparkState>>,
}

pub struct ChipCard {
    pub root: gtk::Box,
    title: gtk::Label,
    dot: gtk::Label,
    subtitle: gtk::Label,
    temp: Metric,
    power: Metric,
    aiclk: Metric,
    voltage: gtk::Label,
    current: gtk::Label,
    memory: gtk::Label,
    fw: gtk::Label,
    pcie: gtk::Label,
}

/// Sync `list_box` and `cache` to the current chip set, and refresh every
/// card's live values in place. `list_box` (the persistent child of the
/// dashboard's `ScrolledWindow`, created once in `main.rs`) is only ever
/// touched to insert/remove a whole card when a chip actually appears or
/// disappears - never on an ordinary poll tick - so the scroll position the
/// user set is untouched.
pub fn populate(list_box: &gtk::Box, cache: &CardCache, state: &AppState) {
    if state.chips.is_empty() {
        if !cache.borrow().is_empty() {
            cache.borrow_mut().clear();
            while let Some(child) = list_box.first_child() {
                list_box.remove(&child);
            }
        }
        if list_box.first_child().is_none() {
            list_box.append(&empty_state(state));
        }
        return;
    }

    // The empty-state placeholder (if any) doesn't belong once chips exist.
    if cache.borrow().is_empty() {
        while let Some(child) = list_box.first_child() {
            list_box.remove(&child);
        }
    }

    let mut cache_mut = cache.borrow_mut();
    cache_mut.retain(|idx, card| {
        let keep = state.chips.contains_key(idx);
        if !keep {
            list_box.remove(&card.root);
        }
        keep
    });

    for (idx, snap) in &state.chips {
        let hist = state.histories.get(idx);
        let card = cache_mut.entry(*idx).or_insert_with(|| {
            let card = build_card();
            list_box.append(&card.root);
            card
        });
        update_card(card, &state.config, snap, hist);
    }
}

fn empty_state(state: &AppState) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.set_margin_top(24);
    b.set_margin_bottom(24);
    b.set_halign(gtk::Align::Center);

    let title = gtk::Label::new(Some("No Tenstorrent devices detected"));
    title.add_css_class("tt-empty-title");
    b.append(&title);

    let body = gtk::Label::new(Some("Checked /dev/tenstorrent via luwen - none found."));
    body.add_css_class("tt-empty-body");
    body.set_wrap(true);
    body.set_justify(gtk::Justification::Center);
    b.append(&body);

    let hint = gtk::Label::new(Some("Verify tt-kmd is loaded and udev permissions are set."));
    hint.add_css_class("tt-empty-body");
    hint.set_wrap(true);
    hint.set_justify(gtk::Justification::Center);
    b.append(&hint);

    for err in &state.last_errors {
        let lbl = gtk::Label::new(Some(&format!("{err}")));
        lbl.add_css_class("tt-crit");
        lbl.add_css_class("tt-footer");
        lbl.set_wrap(true);
        b.append(&lbl);
    }

    b
}

/// Build one chip card's widget tree with placeholder text - populated for
/// real by the first `update_card` call right after this returns.
fn build_card() -> ChipCard {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.add_css_class("tt-card");
    card.set_size_request(CARD_WIDTH, -1);

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let title = gtk::Label::new(None);
    title.add_css_class("tt-title");
    header.append(&title);

    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    header.append(&spacer);

    let dot = gtk::Label::new(Some("●"));
    header.append(&dot);
    card.append(&header);

    let subtitle = gtk::Label::new(None);
    subtitle.add_css_class("tt-subtitle");
    subtitle.set_xalign(0.0);
    card.append(&subtitle);

    card.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

    let temp = build_metric("Temperature");
    card.append(&temp.0);
    let power = build_metric("Power");
    card.append(&power.0);
    let aiclk = build_metric("AI Clock");
    card.append(&aiclk.0);

    let pills = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let (voltage_pill, voltage) = pill("Voltage");
    let (current_pill, current) = pill("Current");
    let (memory_pill, memory) = pill("Memory");
    pills.append(&voltage_pill);
    pills.append(&current_pill);
    pills.append(&memory_pill);
    card.append(&pills);

    card.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let fw = gtk::Label::new(None);
    fw.add_css_class("tt-footer");
    footer.append(&fw);
    let pcie = gtk::Label::new(None);
    pcie.add_css_class("tt-footer");
    footer.append(&pcie);
    card.append(&footer);

    ChipCard {
        root: card,
        title,
        dot,
        subtitle,
        temp: temp.1,
        power: power.1,
        aiclk: aiclk.1,
        voltage,
        current,
        memory,
        fw,
        pcie,
    }
}

/// Push fresh values into an already-built card: label text, severity CSS
/// classes, and sparkline data. No widget is added, removed, or replaced.
fn update_card(card: &mut ChipCard, cfg: &crate::config::Config, snap: &ChipSnapshot, hist: Option<&ChipHistory>) {
    card.title.set_text(&format!("Chip {}", snap.index));
    set_severity_class(&card.dot, severity_dot_class(snap));

    let subtitle_text = match &snap.bus_id {
        Some(bus) => format!("S/N {}  ·  {bus}  ·  {}", snap.board_serial, snap.board_type),
        None => format!("S/N {}  ·  {}", snap.board_serial, snap.board_type),
    };
    card.subtitle.set_text(&subtitle_text);

    update_metric(
        &mut card.temp,
        format!("{:.1} °C", snap.asic_temperature_c),
        snap.asic_temperature_c,
        cfg.temp_warning_c,
        cfg.temp_critical_c,
        format!("limit {:.0} °C", snap.thm_limit_c),
        hist.map(|h| &h.temperature),
        // A few degrees of floor keeps normal thermal noise from filling
        // the whole chart height and reading as a dramatic spike.
        (snap.thm_limit_c * 0.05).max(3.0),
    );

    update_metric(
        &mut card.power,
        format!("{:.1} W", snap.power_w),
        snap.power_fraction() * 100.0,
        cfg.power_warning_fraction * 100.0,
        cfg.power_critical_fraction * 100.0,
        format!("limit {:.0} W", snap.tdp_limit_w),
        hist.map(|h| &h.power),
        (snap.tdp_limit_w * 0.08).max(5.0),
    );

    update_metric(
        &mut card.aiclk,
        format!("{} MHz", snap.aiclk_mhz),
        snap.clock_fraction() * 100.0,
        90.0,
        101.0,
        format!("max {} MHz", snap.aiclk_limit_mhz),
        hist.map(|h| &h.aiclk),
        (snap.aiclk_limit_mhz as f64 * 0.05).max(20.0),
    );

    card.voltage.set_text(&format!("{:.2} V", snap.voltage_v));
    card.current.set_text(&format!("{:.1} A", snap.current_a));
    card.memory.set_text(&memory_text(snap));
    set_severity_class(&card.memory, dram_severity_class(snap));
    card.fw.set_text(&format!("FW {}", snap.fw_bundle_version));

    let pcie_text = match (snap.pcie_current_link_gen, snap.pcie_current_link_width) {
        (Some(link_gen), Some(width)) => format!("PCIe Gen{link_gen} x{width}"),
        _ => "PCIe: n/a".to_string(),
    };
    card.pcie.set_text(&pcie_text);
}

fn memory_text(snap: &ChipSnapshot) -> String {
    let capacity = match snap.dram_capacity_gb {
        Some(gb) => format!("{gb} GB"),
        None => "? GB".to_string(),
    };
    if snap.dram_uncorr_errors > 0 {
        format!("{capacity} · {} ECC!", snap.dram_uncorr_errors)
    } else if snap.dram_corr_errors > 0 {
        format!("{capacity} · {} corr", snap.dram_corr_errors)
    } else {
        format!("{capacity} · {}/{} ch", snap.dram_channels_online, max_expected_channels(snap.dram_capacity_gb))
    }
}

/// Expected channel count for the board's architecture, purely to render
/// "online/expected" - not asserted against, since a wrong guess here must
/// never turn into a false "degraded" reading.
fn max_expected_channels(capacity_gb: Option<u32>) -> u32 {
    match capacity_gb {
        Some(12) => 6, // Wormhole
        Some(32) => 8, // Blackhole
        _ => 8,
    }
}

fn dram_severity_class(snap: &ChipSnapshot) -> &'static str {
    match snap.dram_severity() {
        Severity::Critical => "tt-crit",
        Severity::Warning => "tt-warn",
        Severity::Normal => "tt-good",
    }
}

fn severity_dot_class(snap: &ChipSnapshot) -> &'static str {
    let temp_sev = classify(snap.temp_fraction(), 0.85, 1.0);
    let power_sev = classify(snap.power_fraction(), 0.85, 1.0);
    match temp_sev.max(power_sev).max(snap.dram_severity()) {
        Severity::Critical => "tt-crit",
        Severity::Warning => "tt-warn",
        Severity::Normal => "tt-good",
    }
}

/// Swap a widget's severity CSS class without disturbing anything else -
/// `add_css_class`/`remove_css_class` are idempotent, so this is safe to
/// call every tick even when the class hasn't changed.
fn set_severity_class(widget: &impl IsA<gtk::Widget>, class: &'static str) {
    for c in ["tt-good", "tt-warn", "tt-crit"] {
        if c != class {
            widget.remove_css_class(c);
        }
    }
    widget.add_css_class(class);
}

fn pill(label: &str) -> (gtk::Box, gtk::Label) {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 1);
    b.add_css_class("tt-pill");
    b.set_hexpand(true);

    let l = gtk::Label::new(Some(label));
    l.add_css_class("tt-pill-label");
    l.set_xalign(0.0);
    b.append(&l);

    let v = gtk::Label::new(None);
    v.add_css_class("tt-pill-value");
    v.set_xalign(0.0);
    b.append(&v);

    (b, v)
}

fn build_metric(label: &str) -> (gtk::Box, Metric) {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let lbl = gtk::Label::new(Some(label));
    lbl.add_css_class("tt-metric-label");
    row.append(&lbl);

    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    row.append(&spacer);

    let aux = gtk::Label::new(None);
    aux.add_css_class("tt-metric-aux");
    row.append(&aux);

    let value = gtk::Label::new(None);
    value.add_css_class("tt-metric-value");
    row.append(&value);
    col.append(&row);

    let (spark_area, spark_state) = sparkline();
    col.append(&spark_area);

    (
        col,
        Metric {
            aux,
            value,
            spark_area,
            spark_state,
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn update_metric(
    metric: &mut Metric,
    value_text: String,
    pct_value: f64,
    warn_at: f64,
    crit_at: f64,
    aux_text: String,
    history: Option<&crate::telemetry::History>,
    min_range: f64,
) {
    let sev_class = style::severity_class(pct_value, warn_at, crit_at);
    metric.aux.set_text(&aux_text);
    metric.value.set_text(&value_text);
    set_severity_class(&metric.value, sev_class);

    let points: Vec<(f64, f64)> = history
        .map(|h| h.as_points().iter().copied().collect())
        .unwrap_or_default();
    *metric.spark_state.borrow_mut() = SparkState {
        points,
        color: style::severity_rgb(pct_value, warn_at, crit_at),
        min_range,
    };
    metric.spark_area.queue_draw();
}

/// A tiny cairo-drawn sparkline, built once; `queue_draw` (triggered by
/// `update_metric` via the shared `SparkState`) repaints it with whatever
/// data is current, rather than the whole `DrawingArea` and its
/// `set_draw_func` closure being torn down and recreated every tick.
fn sparkline() -> (gtk::DrawingArea, Rc<RefCell<SparkState>>) {
    let state = Rc::new(RefCell::new(SparkState::default()));

    let area = gtk::DrawingArea::new();
    area.set_content_height(SPARK_HEIGHT);
    area.set_content_width(CARD_WIDTH - 20);
    {
        let state = state.clone();
        area.set_draw_func(move |_area, cr, width, height| {
            let SparkState { points, color, min_range } = &*state.borrow();
            let (r, g, b) = *color;
            if points.len() < 2 {
                return;
            }
            let min = points.iter().map(|(_, v)| *v).fold(f64::INFINITY, f64::min);
            let max = points
                .iter()
                .map(|(_, v)| *v)
                .fold(f64::NEG_INFINITY, f64::max);
            let mid = (min + max) / 2.0;
            let half_span = (max - min).max(*min_range) / 2.0;
            let (min, max) = (mid - half_span, mid + half_span);
            let t_min = points.first().unwrap().0;
            let t_max = points.last().unwrap().0;
            let t_span = (t_max - t_min).max(1e-6);
            let v_span = (max - min).max(1e-6);

            let w = width as f64;
            let h = height as f64;
            let pad = 2.0;

            cr.set_line_width(1.6);
            cr.set_source_rgb(r, g, b);
            for (i, (t, v)) in points.iter().enumerate() {
                let x = pad + ((t - t_min) / t_span) * (w - 2.0 * pad);
                let y = h - pad - ((v - min) / v_span) * (h - 2.0 * pad);
                if i == 0 {
                    cr.move_to(x, y);
                } else {
                    cr.line_to(x, y);
                }
            }
            let _ = cr.stroke();
        });
    }
    (area, state)
}
