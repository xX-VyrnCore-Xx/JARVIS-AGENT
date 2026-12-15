//! Bounded-concurrency admission gate over the pure [`WaitQueue`] (REQ-INF-003).

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use jarvis_domain::queue::{Priority, WaitQueue};
use tokio::sync::Notify;

struct State {
    free: usize,
    queue: WaitQueue,
}

/// Limits how many requests run at once; waiters are served by priority with aging.
pub struct PriorityGate {
    state: Arc<Mutex<State>>,
    wake: Arc<Notify>,
    epoch: Instant,
}

/// Held while a request runs; dropping it admits the next waiter.
pub struct Permit {
    state: Arc<Mutex<State>>,
    wake: Arc<Notify>,
}

impl Drop for Permit {
    fn drop(&mut self) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .free += 1;
        self.wake.notify_waiters();
    }
}

impl PriorityGate {
    /// `slots` concurrent requests; `age_step` per priority level gained while waiting.
    #[must_use]
    pub fn new(slots: usize, age_step: Duration) -> Self {
        let ms = u64::try_from(age_step.as_millis()).unwrap_or(u64::MAX);
        Self {
            state: Arc::new(Mutex::new(State {
                free: slots.max(1),
                queue: WaitQueue::new(ms),
            })),
            wake: Arc::new(Notify::new()),
            epoch: Instant::now(),
        }
    }

    fn ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Waits for a slot until `deadline`. `None` means the deadline passed while queued.
    pub async fn acquire(&self, priority: Priority, deadline: Duration) -> Option<Permit> {
        let now = self.ms();
        let limit = now.saturating_add(u64::try_from(deadline.as_millis()).unwrap_or(u64::MAX));
        let ticket = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .queue
            .push(priority, now, limit);
        loop {
            let notified = self.wake.notified();
            tokio::pin!(notified);
            // Register interest before checking, so a release between check and wait is not lost.
            notified.as_mut().enable();
            let now = self.ms();
            {
                let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                let expired = s.queue.expire(now);
                if expired.contains(&ticket) {
                    drop(s);
                    self.wake.notify_waiters();
                    return None;
                }
                if s.free > 0 && s.queue.leader(now) == Some(ticket) {
                    s.queue.remove(ticket);
                    s.free -= 1;
                    drop(s);
                    self.wake.notify_waiters();
                    return Some(Permit {
                        state: self.state.clone(),
                        wake: self.wake.clone(),
                    });
                }
            }
            let left = Duration::from_millis(limit.saturating_sub(now).max(1));
            let _ = tokio::time::timeout(left.min(Duration::from_millis(50)), notified).await;
        }
    }
}
