//! Background polling thread: repeatedly reads hardware telemetry and ships
//! snapshots to the UI thread over a channel, without blocking rendering.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use luwen::api::chip::Chip;

use crate::telemetry::{detect_chips, read_all, ChipSnapshot, TelemetryError};

/// One polling cycle's worth of results, sent from the background thread to
/// the UI thread.
pub struct PollUpdate {
    pub chips: Vec<ChipSnapshot>,
    pub errors: Vec<TelemetryError>,
}

/// Handle to the background poller. Dropping this (and closing the
/// `shutdown` flag) allows the thread to exit; the thread is a daemon-style
/// loop that also naturally stops if the channel receiver is dropped, since
/// sends will start failing.
pub struct Poller {
    _handle: std::thread::JoinHandle<()>,
    interval_ms: Arc<AtomicU64>,
}

impl Poller {
    /// Spawn the background polling thread with an initial interval.
    /// Returns the handle (for adjusting the interval live) and a receiver
    /// the UI thread should drain each frame.
    pub fn spawn(initial_interval_ms: u64) -> (Self, Receiver<PollUpdate>) {
        let (tx, rx): (Sender<PollUpdate>, Receiver<PollUpdate>) = crossbeam_channel::unbounded();
        let interval_ms = Arc::new(AtomicU64::new(initial_interval_ms.max(50)));
        let interval_for_thread = Arc::clone(&interval_ms);

        let handle = std::thread::Builder::new()
            .name("tt-monitor-poller".into())
            .spawn(move || {
                // Detection performs full chip initialization and is
                // expensive, so it happens once here (and is retried only
                // while zero devices are found, so a card plugged in later
                // is still picked up without repeatedly re-initializing
                // devices that are already up and running).
                let mut detected: Vec<Chip> = Vec::new();

                loop {
                    if detected.is_empty() {
                        match detect_chips() {
                            Ok(chips) => detected = chips,
                            Err(e) => {
                                if tx
                                    .send(PollUpdate {
                                        chips: Vec::new(),
                                        errors: vec![e],
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                                let ms = interval_for_thread.load(Ordering::Relaxed).max(50);
                                std::thread::sleep(Duration::from_millis(ms));
                                continue;
                            }
                        }
                    }

                    let (chips, errors) = read_all(&detected);
                    if tx.send(PollUpdate { chips, errors }).is_err() {
                        // UI side hung up; nothing left to do.
                        break;
                    }
                    let ms = interval_for_thread.load(Ordering::Relaxed).max(50);
                    std::thread::sleep(Duration::from_millis(ms));
                }
            })
            .expect("failed to spawn telemetry polling thread");

        (
            Self {
                _handle: handle,
                interval_ms,
            },
            rx,
        )
    }

    /// Update the poll interval used by the running background thread.
    pub fn set_interval_ms(&self, ms: u64) {
        self.interval_ms.store(ms.max(50), Ordering::Relaxed);
    }
}
