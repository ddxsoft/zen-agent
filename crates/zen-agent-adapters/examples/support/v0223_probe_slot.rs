//! Experimental worker ownership model; production scheduling is implemented in M1.
use std::{
    sync::atomic::{AtomicU8, Ordering},
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct ProbeSlot(AtomicU8);

impl ProbeSlot {
    // 0: healthy idle, 1: running, 2: unhealthy running, 3: unhealthy idle.
    pub fn acquire(&self) -> bool {
        self.0
            .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
    pub fn unhealthy(&self) {
        let _ = self
            .0
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |state| {
                Some(match state {
                    0 => 3,
                    1 => 2,
                    other => other,
                })
            });
    }
    pub fn finished(&self) {
        if self
            .0
            .compare_exchange(1, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            let _ = self
                .0
                .compare_exchange(2, 3, Ordering::SeqCst, Ordering::SeqCst);
        }
    }
    pub fn close(&self, budget: Duration) -> bool {
        let start = Instant::now();
        loop {
            if matches!(self.0.load(Ordering::SeqCst), 0 | 3) {
                return true;
            }
            if start.elapsed() >= budget {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{mpsc, Arc};

    #[test]
    fn stuck_native_call_keeps_slot_and_close_is_bounded() {
        let slot = Arc::new(ProbeSlot::default());
        assert!(slot.acquire());
        let (release_tx, release_rx) = mpsc::sync_channel(0);
        let native_slot = slot.clone();
        let native = std::thread::spawn(move || {
            release_rx.recv().unwrap();
            native_slot.finished();
        });
        slot.unhealthy();
        let start = Instant::now();
        assert!(
            !slot.close(Duration::from_millis(10)),
            "timeout must not mark the native call finished"
        );
        assert!(start.elapsed() < Duration::from_secs(1));
        for _ in 0..1000 {
            assert!(!slot.acquire(), "unhealthy runtime must not grow workers");
        }
        release_tx.send(()).unwrap();
        native.join().unwrap();
        assert!(slot.close(Duration::from_millis(10)));
        assert!(
            !slot.acquire(),
            "finishing a stuck call does not silently recover health"
        );
    }
}
