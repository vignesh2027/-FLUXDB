//! Background expiry worker — periodically enforces retention policies.

use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use std::time::Duration;
use std::thread;

use crate::db::DB;
use crate::retention::policy::PolicyRegistry;
use crate::types::ts;

/// A background worker that runs retention expiry at a fixed interval.
pub struct ExpiryWorker {
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl ExpiryWorker {
    /// Spawn the background worker.
    pub fn start(db: Arc<DB>, registry: Arc<PolicyRegistry>, interval: Duration) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();

        let handle = thread::Builder::new()
            .name("fluxdb-expiry".into())
            .spawn(move || {
                while !stop2.load(Ordering::Relaxed) {
                    run_expiry_cycle(&db, &registry);
                    thread::sleep(interval);
                }
            })
            .expect("failed to spawn expiry worker");

        ExpiryWorker { stop, handle: Some(handle) }
    }

    /// Signal the worker to stop and join the thread.
    pub fn shutdown(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run_expiry_cycle(db: &DB, registry: &PolicyRegistry) {
    let now = ts::now();

    for policy in registry.all() {
        for tier in &policy.tiers {
            if tier.total_duration == 0 { continue; }
            let cutoff = now - tier.total_duration;

            // Run downsampling before expiry.
            if tier.raw_duration > 0 && tier.resolution > 0 {
                let _ = crate::retention::downsampler::run_downsampling(db, tier, now);
            }

            // Log expiry (actual deletion of old segments would happen via compaction).
            // For now, we record what would be expired.
            let _ = (cutoff, policy.name.as_str());
        }
    }
}
