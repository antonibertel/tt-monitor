# tt-monitor

A small, translucent, always-draggable desktop *widget* - not a full
application window - that shows real-time telemetry for Tenstorrent AI
accelerator cards (Wormhole, Blackhole, ...): temperature, power, voltage,
current, clocks, DRAM channel/ECC health, PCIe link state, firmware versions,
and live scrolling sparklines - one card per detected chip. Think "CPU
temperature/load gadget," but for Tenstorrent hardware.

It talks to hardware directly through the [`luwen`](https://crates.io/crates/luwen)
crate (the same Rust library that powers the vendor's `tt-smi`/`pyluwen`
tooling), reading `/dev/tenstorrent` via ioctl. No Python, no `tt-smi`
subprocess, no root required.

![tt-monitor widget showing live per-chip telemetry cards](docs/screenshot.png)

## Features

- One compact card per detected chip, showing:
  - Temperature (°C) with a live sparkline and color-coded warning/critical
    state relative to the thermal limit
  - Power draw (W) vs. the card's TDP limit
  - AI clock (MHz) vs. the card's max clock, plus a derived "load" sparkline
  - Voltage, current
  - DRAM: fixed on-board capacity (12GB Wormhole / 32GB Blackhole), channels
    trained/online, max GDDR temp, and correctable/uncorrectable ECC error
    counts - flagged critical on any uncorrectable error, since that means
    possible silent data corruption. There is no live used/free memory
    reading here because the ASIC firmware doesn't track occupancy at all -
    confirmed against both `luwen`'s telemetry struct and the vendor's own
    `tt-smi`, neither exposes one. Buffer allocation is tracked entirely in
    software by the ML runtime (tt-metal), not the hardware.
  - PCIe link generation/width (current)
  - Board type, serial number, bus address, firmware bundle version
- A background polling thread (default 500 ms, configurable) reads telemetry
  without blocking the UI; chip detection/initialization happens once at
  startup (it's the expensive part), not on every poll tick.
- A friendly empty state when no Tenstorrent hardware is present, instead of
  crashing or showing a blank window.
- Undecorated, translucent, draggable window - drag anywhere on the widget to
  reposition it (e.g. into a corner) and leave it running.
- TOML configuration (`~/.config/tt-monitor/config.toml` by default) covering
  poll interval, chart history duration, temperature/power thresholds, and
  theme (dark/light) - editable live from the in-widget gear icon, persisted
  back to disk on Save.
- Zero assumptions about chip count or generation: it enumerates whatever
  `luwen` finds and lays out that many cards.

## Build

```sh
cargo build --release
```

Requires a recent stable Rust toolchain (edition 2024, e.g. via `rustup`) and
GTK4 development headers to *build* (`libgtk-4-dev` on Ubuntu/Debian). GTK4's
*runtime* libraries ship by default on virtually any modern Ubuntu desktop
(GNOME itself is built on GTK4), so the compiled binary runs on a stock
machine with no extra installs.

## Run

```sh
./target/release/tt-monitor
```

No `sudo` needed - as long as your user has access to `/dev/tenstorrent/*`
(standard udev rules from the `tt-kmd` driver package grant this to the
logged-in user), the app runs unprivileged.

Settings are accessible from the gear icon in the top-right of the widget;
changes are saved to `~/.config/tt-monitor/config.toml` (or your platform's
equivalent config directory) when you click Save. Drag the widget by any
non-interactive area to reposition it on screen.

### Desktop launcher

`start-tt-monitor.desktop` / `stop-tt-monitor.desktop` on the Desktop, backed
by `~/.local/bin/tt-monitor-start.sh` / `tt-monitor-stop.sh`, start/stop the
widget as a detached background process tracked via
`~/.cache/tt-monitor.pid`, so it can be launched from a desktop icon or added
to your session's startup applications to auto-launch on login.

### A note on "always on top" and screen positioning

This widget deliberately does **not** depend on `gtk4-layer-shell` for
Wayland layer-shell placement/pinning: Ubuntu only packages that library's
GTK3 build (there is no `gtk4-layer-shell-0.pc` shipped via apt), so using it
would force anyone running this to compile a system library from source
first - not acceptable for a "just run it" widget. Instead, this is a plain
undecorated GTK4 window: drag it wherever you like once per session, and if
your window manager has its own always-on-top toggle (many tiling WMs and
some GNOME extensions do), you can apply that to the widget like any other
window.

## Testing

```sh
cargo test              # unit tests only - no hardware required, safe for CI
TT_MONITOR_HW_TESTS=1 cargo test hardware_smoke_test -- --nocapture
                         # optional: reads real telemetry from attached hardware
cargo clippy --all-targets -- -D warnings
```

Unit tests cover ring-buffer/history trimming, threshold classification,
fraction-of-limit math, TOML config round-tripping and sanitization of
malformed/out-of-range values, and firmware version formatting - all against
synthetic data, so they pass with no Tenstorrent card attached.

## Portability

This is built to run unmodified on any Linux machine with:

- A Tenstorrent accelerator card of any currently-supported generation
  (Wormhole, Blackhole, ...) - chip count and board type are discovered at
  runtime via `luwen::pci::detect_chips()`, never hardcoded.
- A recent `tt-kmd` kernel driver exposing `/dev/tenstorrent/N` character
  devices with udev permissions for the running user.
- Firmware compatible with `luwen` 0.8.x telemetry (i.e., whatever firmware
  ships alongside a current `tt-smi`/`pyluwen` install - no attempt is made
  to support older/mismatched firmware or driver versions).
- GTK4 runtime libraries, present by default on any modern GNOME-based
  desktop (and installable via `apt install libgtk-4-1` elsewhere).

There is nothing in the code that assumes a specific number of chips, a
specific board type (e.g. p300c), or a specific host topology - the app was
validated here against 4x Blackhole p300c cards, but the same binary should
work as-is on a single Wormhole n150, an 8-card Galaxy, etc., showing however
many cards `luwen` enumerates.

## Architecture

```
src/
  main.rs        - gtk4 Application bootstrap, undecorated draggable window
  config.rs      - TOML config: load/save/sanitize, OS config dir via `dirs`
  telemetry.rs    - luwen-backed chip detection + telemetry read + ring buffers
  poller.rs       - background polling thread, crossbeam-channel to the UI
  app.rs          - AppState: owns config/history/poller, no GTK dependency
  ui/
    mod.rs        - refresh orchestration on every poll tick/interaction
    style.rs      - CSS stylesheet, theme class switching, severity colors
    top_bar.rs     - title, device count summary, settings toggle
    settings.rs    - settings panel (spin buttons/switches -> pending config)
    dashboard.rs   - per-chip cards, cairo-drawn sparklines, empty state
```

Tech stack: `gtk4` (GTK 4 bindings) for the widget UI, drawn via `cairo` for
sparklines, `luwen` 0.8.5 for hardware access, `crossbeam-channel` for the
poller->UI channel, `serde`/`toml` + `dirs` for configuration, `anyhow`/
`thiserror` for error handling at I/O boundaries.

The UI is refreshed in place on every poll tick rather than torn down and
rebuilt: per-chip cards are built once and cached (`ui::dashboard::CardCache`),
then subsequent ticks only update label text, swap severity CSS classes, and
redraw sparklines - a widget is only added/removed when a chip actually
appears or disappears. The top bar and its buttons are permanent for the
same reason. This keeps polling at ~500ms from causing any visible flicker
or disturbing user state like scroll position.

## License

MIT - see [LICENSE](LICENSE).
