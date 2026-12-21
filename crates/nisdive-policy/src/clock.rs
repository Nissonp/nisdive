use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub trait Clock: Send + Sync {
    fn now_unix_ms(&self) -> u128;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_unix_ms(&self) -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    }
}

pub struct ManualClock {
    ms: Mutex<u128>,
}

impl ManualClock {
    pub fn new(ms: u128) -> Self {
        Self { ms: Mutex::new(ms) }
    }

    pub fn advance(&self, by: u128) {
        let mut guard = self.ms.lock().expect("clock lock");
        *guard = guard.saturating_add(by);
    }
}

impl Clock for ManualClock {
    fn now_unix_ms(&self) -> u128 {
        *self.ms.lock().expect("clock lock")
    }
}
