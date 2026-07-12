//! Top title bar: app name, device count summary, settings toggle, close.
//!
//! Built exactly once (see `build`) and never torn down afterwards - only
//! `refresh` runs on every poll tick, updating the two labels and the gear
//! icon in place. Recreating this row every tick (the previous approach)
//! visibly flickered the buttons and could momentarily eat clicks aimed at
//! a widget that had just been destroyed and replaced.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;

use crate::app::AppState;

#[derive(Clone)]
pub struct TopBar {
    pub widget: gtk::Widget,
    summary: gtk::Label,
    settings_btn: gtk::ToggleButton,
    settings_btn_handler: Rc<glib::SignalHandlerId>,
}

pub fn build(state: &Rc<RefCell<AppState>>, rebuild: Rc<dyn Fn()>) -> TopBar {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_margin_bottom(4);
    row.set_margin_start(6);

    let title = gtk::Label::new(Some("TT Monitor"));
    title.add_css_class("tt-title");
    row.append(&title);

    let summary = gtk::Label::new(None);
    summary.add_css_class("tt-subtitle");
    row.append(&summary);

    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    row.append(&spacer);

    // A `ToggleButton` (not a plain `Button`) so the settings panel's
    // open/closed state shows as a "pressed" gear rather than by swapping
    // its glyph to "✕" - which used to sit right next to the window's own
    // close button and read as two close icons.
    let settings_btn = gtk::ToggleButton::builder().label("⚙").build();
    settings_btn.add_css_class("tt-icon-btn");
    settings_btn.add_css_class("flat");
    settings_btn.set_active(state.borrow().show_settings);
    let settings_btn_handler = {
        let state = state.clone();
        settings_btn.connect_toggled(move |btn| {
            state.borrow_mut().show_settings = btn.is_active();
            rebuild();
        })
    };
    row.append(&settings_btn);

    let close_btn = gtk::Button::with_label("✕");
    close_btn.add_css_class("tt-icon-btn");
    close_btn.add_css_class("flat");
    close_btn.connect_clicked(|btn| {
        if let Some(win) = btn.root().and_then(|r| r.downcast::<gtk::Window>().ok()) {
            win.close();
        }
    });
    row.append(&close_btn);

    let top_bar = TopBar {
        widget: row.upcast(),
        summary,
        settings_btn,
        settings_btn_handler: Rc::new(settings_btn_handler),
    };
    top_bar.refresh(&state.borrow());
    top_bar
}

impl TopBar {
    /// Update the live bits in place: device count, staleness, and which
    /// icon the settings button shows. Never adds/removes/recreates a
    /// widget, so it's safe to call on every poll tick with no visible
    /// flicker and no risk of disrupting an in-progress click.
    pub fn refresh(&self, state: &AppState) {
        let summary_text = match state.chips.len() {
            0 => "no devices".to_string(),
            1 => "1 device".to_string(),
            n => format!("{n} devices"),
        };
        self.summary.set_text(&summary_text);

        // Block the `toggled` handler while syncing programmatically: if
        // this actually flips the button's active state (e.g. Escape
        // closing the panel, rather than a click on this button), GTK
        // fires `toggled` synchronously and the handler would try to
        // borrow `state` mutably while the caller's borrow (passed into
        // this very function) is still live - a re-entrant `RefCell`
        // panic that aborts the process.
        self.settings_btn.block_signal(&self.settings_btn_handler);
        self.settings_btn.set_active(state.show_settings);
        self.settings_btn.unblock_signal(&self.settings_btn_handler);
    }
}
