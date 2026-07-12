//! Settings panel: every control edits `state.config` directly and applies
//! immediately (persisted to disk, poller re-tuned) - no Save/Discard step.
//! Out-of-range values are silently clamped by `Config::sanitized`.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;

use crate::app::AppState;
use crate::config::Theme;

pub fn build(state: &Rc<RefCell<AppState>>, rebuild: Rc<dyn Fn()>) -> gtk::Widget {
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 6);
    panel.set_margin_top(6);
    panel.set_margin_bottom(6);
    panel.add_css_class("tt-card");

    let title = gtk::Label::new(Some("Settings"));
    title.add_css_class("tt-title");
    title.set_xalign(0.0);
    panel.append(&title);

    let cfg = state.borrow().config.clone();

    panel.append(&spin_row(
        "Poll interval (ms)",
        cfg.poll_interval_ms as f64,
        50.0,
        5000.0,
        50.0,
        apply_fn(state, rebuild.clone(), |c, v| c.poll_interval_ms = v as u64),
    ));

    panel.append(&spin_row(
        "History (s)",
        cfg.history_seconds as f64,
        10.0,
        600.0,
        10.0,
        apply_fn(state, rebuild.clone(), |c, v| c.history_seconds = v as u64),
    ));

    panel.append(&spin_row(
        "Temp warning (°C)",
        cfg.temp_warning_c,
        30.0,
        130.0,
        1.0,
        apply_fn(state, rebuild.clone(), |c, v| c.temp_warning_c = v),
    ));

    panel.append(&spin_row(
        "Temp critical (°C)",
        cfg.temp_critical_c,
        30.0,
        130.0,
        1.0,
        apply_fn(state, rebuild.clone(), |c, v| c.temp_critical_c = v),
    ));

    panel.append(&spin_row(
        "Power warning (frac TDP)",
        cfg.power_warning_fraction,
        0.1,
        1.5,
        0.05,
        apply_fn(state, rebuild.clone(), |c, v| c.power_warning_fraction = v),
    ));

    panel.append(&spin_row(
        "Power critical (frac TDP)",
        cfg.power_critical_fraction,
        0.1,
        2.0,
        0.05,
        apply_fn(state, rebuild.clone(), |c, v| c.power_critical_fraction = v),
    ));

    let top_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let top_lbl = gtk::Label::new(Some("Always on top"));
    top_lbl.add_css_class("tt-metric-label");
    top_lbl.set_hexpand(true);
    top_lbl.set_xalign(0.0);
    top_row.append(&top_lbl);
    let top_switch = gtk::Switch::new();
    top_switch.set_active(cfg.always_on_top);
    {
        let state = state.clone();
        let rebuild = rebuild.clone();
        top_switch.connect_state_set(move |_, v| {
            state.borrow_mut().config.always_on_top = v;
            state.borrow_mut().apply_settings();
            rebuild();
            glib::Propagation::Proceed
        });
    }
    top_row.append(&top_switch);
    panel.append(&top_row);

    let theme_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let theme_lbl = gtk::Label::new(Some("Theme"));
    theme_lbl.add_css_class("tt-metric-label");
    theme_lbl.set_hexpand(true);
    theme_lbl.set_xalign(0.0);
    theme_row.append(&theme_lbl);
    let dark_btn = gtk::ToggleButton::with_label("Dark");
    let light_btn = gtk::ToggleButton::with_label("Light");
    light_btn.set_group(Some(&dark_btn));
    match cfg.theme {
        Theme::Dark => dark_btn.set_active(true),
        Theme::Light => light_btn.set_active(true),
    }
    {
        let state = state.clone();
        let rebuild = rebuild.clone();
        dark_btn.connect_toggled(move |b| {
            if b.is_active() {
                state.borrow_mut().config.theme = Theme::Dark;
                state.borrow_mut().apply_settings();
                rebuild();
            }
        });
    }
    {
        let state = state.clone();
        let rebuild = rebuild.clone();
        light_btn.connect_toggled(move |b| {
            if b.is_active() {
                state.borrow_mut().config.theme = Theme::Light;
                state.borrow_mut().apply_settings();
                rebuild();
            }
        });
    }
    theme_row.append(&dark_btn);
    theme_row.append(&light_btn);
    panel.append(&theme_row);

    if let Some(path) = crate::config::Config::config_path() {
        let path_lbl = gtk::Label::new(Some(&format!("Saved to: {}", path.display())));
        path_lbl.add_css_class("tt-footer");
        path_lbl.set_wrap(true);
        path_lbl.set_xalign(0.0);
        panel.append(&path_lbl);
    }

    panel.upcast()
}

/// Build an `on_change` closure that mutates `state.config` via `set`,
/// applies it (sanitize + persist + re-tune poller), and triggers a rebuild.
fn apply_fn(
    state: &Rc<RefCell<AppState>>,
    rebuild: Rc<dyn Fn()>,
    set: impl Fn(&mut crate::config::Config, f64) + 'static,
) -> impl Fn(f64) + 'static {
    let state = state.clone();
    move |v| {
        set(&mut state.borrow_mut().config, v);
        state.borrow_mut().apply_settings();
        rebuild();
    }
}

fn spin_row(
    label: &str,
    value: f64,
    min: f64,
    max: f64,
    step: f64,
    on_change: impl Fn(f64) + 'static,
) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let lbl = gtk::Label::new(Some(label));
    lbl.add_css_class("tt-metric-label");
    lbl.set_hexpand(true);
    lbl.set_xalign(0.0);
    row.append(&lbl);

    let adj = gtk::Adjustment::new(value, min, max, step, step, 0.0);
    let spin = gtk::SpinButton::new(Some(&adj), step, 2);
    spin.set_digits(if step.fract() != 0.0 { 2 } else { 0 });
    spin.connect_value_changed(move |s| on_change(s.value()));
    row.append(&spin);

    row
}
