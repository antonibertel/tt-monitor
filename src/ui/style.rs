//! Visual styling: a single CSS stylesheet covering both themes, switched
//! via a `dark`/`light` class on the root widget.

use crate::config::Theme;
use gtk::gdk;
use gtk::prelude::*;

pub const GOOD: &str = "#4CC98A";
pub const WARN: &str = "#F0B42A";
pub const CRIT: &str = "#E55C5C";

const CSS: &str = r#"
window { background-color: transparent; }
window.tt-monitor-window { background-color: transparent; }

.tt-monitor-root { border-radius: 12px; padding: 2px; }
.tt-monitor-root.dark { background-color: rgba(22, 24, 29, 0.55); color: #E8E9ED; }
.tt-monitor-root.light { background-color: rgba(233, 234, 238, 0.55); color: #1A1B1E; }

.tt-title { font-weight: 700; font-size: 14px; }
.tt-subtitle { opacity: 0.6; font-size: 11px; }

.tt-card { border-radius: 10px; padding: 10px; margin: 4px 0; }
.dark .tt-card { background-color: rgba(34, 37, 43, 0.55); }
.light .tt-card { background-color: rgba(243, 244, 247, 0.55); }

.tt-pill { border-radius: 8px; padding: 4px 8px; }
.dark .tt-pill { background-color: #2C3038; }
.light .tt-pill { background-color: #E2E4EA; }

.tt-metric-label { font-size: 12px; opacity: 0.85; }
.tt-metric-aux { font-size: 10px; opacity: 0.55; }
.tt-metric-value { font-weight: 700; font-size: 12px; }
.tt-pill-label { font-size: 10px; opacity: 0.6; }
.tt-pill-value { font-weight: 700; font-size: 12px; }
.tt-footer { font-size: 10px; opacity: 0.6; }

.tt-good { color: #4CC98A; }
.tt-warn { color: #F0B42A; }
.tt-crit { color: #E55C5C; }

.tt-empty-title { font-size: 14px; font-weight: 700; }
.tt-empty-body { font-size: 11px; opacity: 0.6; }

button.tt-icon-btn { min-width: 22px; min-height: 22px; padding: 2px; border-radius: 6px; }

.tt-resize-grip { font-size: 11px; opacity: 0.35; padding: 0 4px 2px 0; }
.tt-resize-grip:hover { opacity: 0.8; }
"#;

pub fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(
        &gdk::Display::default().expect("no default display"),
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

pub fn theme_class(theme: Theme) -> &'static str {
    match theme {
        Theme::Dark => "dark",
        Theme::Light => "light",
    }
}

/// Swap the `dark`/`light` CSS class on a widget to match the theme.
pub fn apply_theme_class(widget: &impl IsA<gtk::Widget>, theme: Theme) {
    widget.remove_css_class("dark");
    widget.remove_css_class("light");
    widget.add_css_class(theme_class(theme));
}

pub fn severity_class(value: f64, warn_at: f64, crit_at: f64) -> &'static str {
    match crate::telemetry::classify(value, warn_at, crit_at) {
        crate::telemetry::Severity::Critical => "tt-crit",
        crate::telemetry::Severity::Warning => "tt-warn",
        crate::telemetry::Severity::Normal => "tt-good",
    }
}

pub fn severity_rgb(value: f64, warn_at: f64, crit_at: f64) -> (f64, f64, f64) {
    match crate::telemetry::classify(value, warn_at, crit_at) {
        crate::telemetry::Severity::Critical => hex_to_rgb(CRIT),
        crate::telemetry::Severity::Warning => hex_to_rgb(WARN),
        crate::telemetry::Severity::Normal => hex_to_rgb(GOOD),
    }
}

fn hex_to_rgb(hex: &str) -> (f64, f64, f64) {
    let h = hex.trim_start_matches('#');
    let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(0) as f64 / 255.0;
    let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(0) as f64 / 255.0;
    let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(0) as f64 / 255.0;
    (r, g, b)
}
