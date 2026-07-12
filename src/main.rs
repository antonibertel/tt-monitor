//! tt-monitor: a small always-on-top desktop widget showing real-time
//! telemetry for Tenstorrent AI accelerator cards (Wormhole, Blackhole, ...),
//! read directly via the `luwen` UMD crate - no vendor Python tooling
//! required.

mod app;
mod config;
mod poller;
mod telemetry;
mod ui;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::Application;

const APP_ID: &str = "com.tenstorrent.tt-monitor";
/// Cap the widget's own height at this many pixels; beyond that, the chip
/// list scrolls internally rather than growing the window without bound.
const MAX_LIST_HEIGHT: i32 = 480;
const MIN_WIDTH: i32 = 220;
const MIN_HEIGHT: i32 = 200;

/// Self-referencing holder for the rebuild callback: children need a handle
/// to trigger a re-render, but the callback itself is defined in terms of
/// that same handle.
type RebuildCbHolder = Rc<RefCell<Option<Rc<dyn Fn()>>>>;

fn main() -> glib::ExitCode {
    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_ui);
    app.run()
}

fn build_ui(app: &Application) {
    ui::style::load_css();

    let state = Rc::new(RefCell::new(app::AppState::new()));

    // Plain small undecorated window - the closest portable widget look
    // achievable with only what ships on a stock Ubuntu install. True
    // Wayland layer-shell placement/always-on-top would need
    // `gtk4-layer-shell`, but Ubuntu only packages that library's GTK3
    // build (no `gtk4-layer-shell-0.pc`), so relying on it would force
    // users to compile a system library from source - not acceptable for
    // a "just run it" widget. The window manager's own always-on-top
    // (if the user enables it, e.g. via a WM keybinding) still applies.
    let (init_width, init_height) = {
        let cfg = &state.borrow().config;
        (cfg.window_width, cfg.window_height)
    };
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("tt-monitor")
        .default_width(init_width)
        .default_height(init_height)
        .resizable(true)
        .decorated(false)
        .build();

    // Wrapping the content in a `WindowHandle` lets the user drag the widget
    // by any non-interactive area, using the compositor's native window
    // move - the closest portable equivalent to dragging a plain window
    // when there's no title bar (works as a plain-window fallback on
    // setups without wlr-layer-shell; on layer-shell surfaces the
    // compositor may or may not honor it).
    let handle = gtk::WindowHandle::new();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
    root.add_css_class("tt-monitor-root");
    root.set_margin_top(10);
    root.set_margin_bottom(10);
    root.set_margin_start(12);
    root.set_margin_end(12);
    handle.set_child(Some(&root));
    window.set_child(Some(&handle));

    // Persistent slots: created once and never torn down, so anything
    // stateful attached to them (dashboard scroll position, top-bar
    // buttons) survives a rebuild instead of resetting - or visibly
    // flickering - every poll tick.
    let settings_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let dashboard_list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let dashboard_scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .max_content_height(MAX_LIST_HEIGHT)
        .propagate_natural_height(true)
        .child(&dashboard_list)
        .build();
    // Without a vexpand'd child, the window has no reason to accept a
    // height beyond its content's natural size - it snaps back on every
    // relayout, which is why an interactive resize grew width fine but
    // silently refused to grow height. Letting the scroller claim any
    // extra vertical space lets the window actually hold a taller size.
    dashboard_scroller.set_vexpand(true);

    // Undecorated windows get no OS-drawn resize handles, so provide our
    // own: a small grip in the bottom-right corner. Rather than tracking
    // drag deltas and poking `default_size` (which GTK4 only honors before
    // a window is first shown - it's a no-op on an already-mapped Wayland
    // toplevel, which is why resizing silently did nothing), this asks the
    // compositor to perform a real interactive resize via
    // `Toplevel::begin_resize`, the same mechanism `WindowHandle` uses for
    // drag-to-move.
    window.set_size_request(MIN_WIDTH, MIN_HEIGHT);

    let resize_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let grip = gtk::Label::new(Some("⤡"));
    grip.add_css_class("tt-resize-grip");
    grip.set_cursor_from_name(Some("nwse-resize"));
    resize_row.set_halign(gtk::Align::End);
    resize_row.append(&grip);

    let resize_click = gtk::GestureClick::new();
    resize_click.set_button(gdk::BUTTON_PRIMARY);
    {
        let window = window.clone();
        resize_click.connect_pressed(move |gesture, _n_press, x, y| {
            let Some(surface) = window.surface() else { return };
            let Ok(toplevel) = surface.downcast::<gdk::Toplevel>() else { return };
            let Some(device) = gesture.device() else { return };
            let Some(widget) = gesture.widget() else { return };
            let point = gtk::graphene::Point::new(x as f32, y as f32);
            let (root_x, root_y) = widget
                .compute_point(&window, &point)
                .map(|p| (p.x() as f64, p.y() as f64))
                .unwrap_or((x, y));
            toplevel.begin_resize(
                gdk::SurfaceEdge::SouthEast,
                Some(&device),
                gesture.current_button() as i32,
                root_x,
                root_y,
                gesture.current_event_time(),
            );
        });
    }
    grip.add_controller(resize_click);

    // `rebuild_cb` is handed to every interactive child so button/switch
    // callbacks can trigger a re-render; it needs to reference itself
    // (children may cause a rebuild that re-creates children with the same
    // callback), hence the RefCell<Option<..>> indirection. `slots` has the
    // same chicken-and-egg problem here: the top bar (built once, below)
    // needs a `rebuild_cb` clone for its buttons, but `rebuild_cb`'s body
    // needs the finished `Slots` (which includes that same top bar) to call
    // `ui::rebuild` - so `slots` is threaded through an identical
    // RefCell<Option<..>> holder, filled in once both sides exist.
    //
    // The actual rebuild is deferred to the next main-loop iteration via
    // `idle_add_local_once` rather than run synchronously: a button/switch
    // calling this from inside its own signal handler must not have its own
    // widget torn down and recreated while that handler is still on the
    // call stack (GTK does not support that, and it was crashing the app).
    let holder: RebuildCbHolder = Rc::new(RefCell::new(None));
    let slots_holder: Rc<RefCell<Option<ui::Slots>>> = Rc::new(RefCell::new(None));
    let rebuild_cb: Rc<dyn Fn()> = {
        let state = state.clone();
        let holder_for_closure = holder.clone();
        let slots_holder = slots_holder.clone();
        let cb: Rc<dyn Fn()> = Rc::new(move || {
            let cb = holder_for_closure
                .borrow()
                .clone()
                .expect("rebuild callback initialized before first use");
            let state = state.clone();
            let slots_holder = slots_holder.clone();
            glib::idle_add_local_once(move || {
                let slots = slots_holder
                    .borrow()
                    .clone()
                    .expect("slots initialized before first use");
                ui::rebuild(&state, &slots, &cb);
            });
        });
        *holder.borrow_mut() = Some(cb.clone());
        cb
    };

    let top_bar = ui::top_bar::build(&state, rebuild_cb.clone());
    root.append(&top_bar.widget);
    root.append(&settings_slot);
    root.append(&dashboard_scroller);
    root.append(&resize_row);

    let slots = ui::Slots {
        root: root.clone(),
        top_bar,
        settings: settings_slot,
        dashboard_list,
        card_cache: ui::dashboard::new_cache(),
    };
    *slots_holder.borrow_mut() = Some(slots);

    // Persist the final window size (not position - Wayland gives clients
    // no way to read or set that) so the next launch reopens at the same
    // size. Reads the widget's actual allocated size, not `default_size`:
    // an interactive (compositor-driven) resize changes the former but
    // never touches the latter.
    {
        let state = state.clone();
        window.connect_close_request(move |win| {
            let mut s = state.borrow_mut();
            s.config.window_width = win.width();
            s.config.window_height = win.height();
            if let Err(e) = s.config.save() {
                eprintln!("tt-monitor: failed to save window size: {e:#}");
            }
            glib::Propagation::Proceed
        });
    }

    // Escape closes the settings panel if it's open, otherwise closes the
    // app - both read as "back out one level" and match the close button's
    // own behavior.
    {
        let state = state.clone();
        let rebuild_cb = rebuild_cb.clone();
        let win_to_close = window.clone();
        // Handled on release, not press: auto-repeat sends multiple
        // key-pressed events for a single held keystroke, which - on
        // press - would close the settings panel on the first event and
        // then immediately close the whole window on the repeat, before
        // the user's finger even left the key. Release fires exactly once
        // per physical keystroke.
        let key_controller = gtk::EventControllerKey::new();
        key_controller.connect_key_released(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                let showing = state.borrow().show_settings;
                if showing {
                    state.borrow_mut().show_settings = false;
                    rebuild_cb();
                } else {
                    win_to_close.close();
                }
            }
        });
        window.add_controller(key_controller);
    }

    rebuild_cb();
    window.present();

    let poll_interval = state.borrow().config.poll_interval_ms.max(50);
    glib::timeout_add_local(Duration::from_millis(poll_interval.min(500)), move || {
        let changed = state.borrow_mut().drain_updates();
        if changed || state.borrow().last_poll_at.is_none() {
            rebuild_cb();
        }
        glib::ControlFlow::Continue
    });
}
