pub mod dashboard;
pub mod settings;
pub mod style;
pub mod top_bar;

use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;

use crate::app::AppState;

/// The widget's persistent top-level slots, created once at startup and
/// never torn down. Keeping them alive across poll ticks means anything
/// stateful attached to them - the dashboard's scroll position, and now
/// the top bar's buttons - survives a rebuild instead of resetting (or
/// visibly flickering) every tick.
#[derive(Clone)]
pub struct Slots {
    /// The outer container all other slots live under; theme classes are
    /// applied here so CSS descendant selectors (`.dark .tt-card` etc.)
    /// reach every slot.
    pub root: gtk::Box,
    pub top_bar: top_bar::TopBar,
    pub settings: gtk::Box,
    /// The list box living inside the persistent dashboard `ScrolledWindow`
    /// (that window itself is built once in `main.rs`). Cards are only
    /// added/removed here when a chip appears/disappears - see
    /// `dashboard::populate` - so the `ScrolledWindow`'s adjustment (the
    /// user's scroll position) is never disturbed by an ordinary tick.
    pub dashboard_list: gtk::Box,
    /// Per-chip card widgets, cached across ticks and updated in place.
    pub card_cache: dashboard::CardCache,
}

/// Refresh the widget from the current state. Cheap enough to call on every
/// poll tick and every user interaction. Only the dashboard's *contents*
/// (chip cards, sparklines) and the settings panel (only when opened or
/// closed) are ever created/destroyed here - the top bar and its buttons
/// are permanent widgets, just relabeled in place.
pub fn rebuild(state: &Rc<RefCell<AppState>>, slots: &Slots, rebuild_cb: &Rc<dyn Fn()>) {
    let theme = state.borrow().config.theme;
    style::apply_theme_class(&slots.root, theme);

    slots.top_bar.refresh(&state.borrow());

    let show_settings = state.borrow().show_settings;
    let settings_open = slots.settings.first_child().is_some();
    if show_settings && !settings_open {
        slots.settings.append(&settings::build(state, rebuild_cb.clone()));
    } else if !show_settings && settings_open {
        clear(&slots.settings);
    }

    dashboard::populate(&slots.dashboard_list, &slots.card_cache, &state.borrow());
}

fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}
