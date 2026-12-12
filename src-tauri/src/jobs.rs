//! Registry of running jobs (scans, applies, undos, transfers) so any of them
//! can be cancelled by ID, plus a progress-event throttle.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct JobRegistry {
    running: Mutex<HashMap<String, CancellationToken>>,
}

impl JobRegistry {
    /// Register a job and get the token its task must watch.
    pub fn start(&self, id: &str) -> CancellationToken {
        let token = CancellationToken::new();
        self.lock().insert(id.to_string(), token.clone());
        token
    }

    /// Request cancellation. Returns `false` if no such job is running
    /// (already finished or unknown) — cancelling is idempotent.
    pub fn cancel(&self, id: &str) -> bool {
        match self.lock().get(id) {
            Some(token) => {
                token.cancel();
                true
            }
            None => false,
        }
    }

    /// Remove a finished job.
    pub fn finish(&self, id: &str) {
        self.lock().remove(id);
    }

    #[cfg(test)]
    pub fn is_running(&self, id: &str) -> bool {
        self.lock().contains_key(id)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, CancellationToken>> {
        self.running.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Lets a job emit progress at most once per `every` (default 100 ms ≈ 10/s),
/// as the contract promises. Final events bypass the throttle.
pub struct Throttle {
    every: Duration,
    last: Option<Instant>,
}

impl Default for Throttle {
    fn default() -> Self {
        Self::new(Duration::from_millis(100))
    }
}

impl Throttle {
    pub fn new(every: Duration) -> Self {
        Self { every, last: None }
    }

    pub fn ready(&mut self) -> bool {
        let now = Instant::now();
        match self.last {
            Some(t) if now.duration_since(t) < self.every => false,
            _ => {
                self.last = Some(now);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_flips_token_and_is_idempotent() {
        let jobs = JobRegistry::default();
        let token = jobs.start("op-1");
        assert!(jobs.is_running("op-1"));
        assert!(jobs.cancel("op-1"));
        assert!(token.is_cancelled());
        assert!(jobs.cancel("op-1"));
        jobs.finish("op-1");
        assert!(!jobs.cancel("op-1"));
        assert!(!jobs.is_running("op-1"));
    }

    #[test]
    fn throttle_limits_rate() {
        let mut t = Throttle::new(Duration::from_secs(60));
        assert!(t.ready());
        assert!(!t.ready());
    }
}
