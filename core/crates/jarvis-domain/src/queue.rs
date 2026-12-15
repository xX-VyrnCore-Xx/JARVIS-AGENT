//! Admission queue with priorities, deadlines and starvation prevention (REQ-INF-003). Pure: the
//! caller supplies the clock (milliseconds), so behaviour is deterministic and testable.

/// Request priority; higher wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    /// Background work.
    Background = 1,
    /// Ordinary work.
    Normal = 2,
    /// A person is waiting on the answer.
    Interactive = 3,
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    id: u64,
    base: u64,
    enqueued_ms: u64,
    deadline_ms: u64,
}

/// Waiting requests. Effective priority = base + one level per `age_step_ms` waited, so a low
/// priority request is eventually served even under a constant stream of high-priority ones.
#[derive(Debug)]
pub struct WaitQueue {
    entries: Vec<Entry>,
    next_id: u64,
    age_step_ms: u64,
}

impl WaitQueue {
    /// Creates a queue; `age_step_ms` is how long a request waits to gain one priority level.
    #[must_use]
    pub fn new(age_step_ms: u64) -> Self {
        Self {
            entries: Vec::new(),
            next_id: 0,
            age_step_ms: age_step_ms.max(1),
        }
    }

    /// Adds a waiter and returns its ticket.
    pub fn push(&mut self, priority: Priority, now_ms: u64, deadline_ms: u64) -> u64 {
        self.next_id += 1;
        self.entries.push(Entry {
            id: self.next_id,
            base: priority as u64,
            enqueued_ms: now_ms,
            deadline_ms,
        });
        self.next_id
    }

    /// Removes and returns the tickets whose deadline has passed.
    pub fn expire(&mut self, now_ms: u64) -> Vec<u64> {
        let (dead, live): (Vec<_>, Vec<_>) = self
            .entries
            .iter()
            .copied()
            .partition(|e| e.deadline_ms <= now_ms);
        self.entries = live;
        dead.into_iter().map(|e| e.id).collect()
    }

    fn score(&self, e: &Entry, now_ms: u64) -> u64 {
        e.base + now_ms.saturating_sub(e.enqueued_ms) / self.age_step_ms
    }

    /// The ticket that should be served next, without removing it. Ties go to the oldest.
    #[must_use]
    pub fn leader(&self, now_ms: u64) -> Option<u64> {
        self.entries
            .iter()
            .max_by(|a, b| {
                self.score(a, now_ms)
                    .cmp(&self.score(b, now_ms))
                    .then(b.id.cmp(&a.id))
            })
            .map(|e| e.id)
    }

    /// Removes a ticket (served or abandoned).
    pub fn remove(&mut self, id: u64) {
        self.entries.retain(|e| e.id != id);
    }

    /// Waiters.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// No waiters.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(q: &mut WaitQueue, mut now: u64, step: u64) -> Vec<u64> {
        let mut out = Vec::new();
        while let Some(id) = q.leader(now) {
            q.remove(id);
            out.push(id);
            now += step;
        }
        out
    }

    #[test]
    fn higher_priority_first_then_fifo() {
        let mut q = WaitQueue::new(60_000);
        let (a, b, c) = (
            q.push(Priority::Background, 0, 99_999),
            q.push(Priority::Interactive, 1, 99_999),
            q.push(Priority::Interactive, 2, 99_999),
        );
        assert_eq!(drain(&mut q, 10, 1), [b, c, a]);
    }

    #[test]
    fn a_waiting_low_priority_request_eventually_overtakes_a_stream_of_high_priority_ones() {
        let mut q = WaitQueue::new(1_000);
        let low = q.push(Priority::Background, 0, 1_000_000);
        // Two seconds later a fresh interactive request arrives: low has aged by 2 levels (1+2=3)
        // and ties with it, and being older it wins.
        let hi = q.push(Priority::Interactive, 2_000, 1_000_000);
        assert_eq!(q.leader(2_000), Some(low));
        q.remove(low);
        assert_eq!(q.leader(2_000), Some(hi));
        // Before it has aged enough, the fresh high-priority request goes first.
        let mut q = WaitQueue::new(1_000);
        let low = q.push(Priority::Background, 0, 1_000_000);
        let hi = q.push(Priority::Interactive, 500, 1_000_000);
        assert_eq!(q.leader(500), Some(hi));
        assert_eq!(drain(&mut q, 500, 1), [hi, low]);
    }

    #[test]
    fn deadlines_expire_waiters() {
        let mut q = WaitQueue::new(1_000);
        let (a, b) = (
            q.push(Priority::Normal, 0, 100),
            q.push(Priority::Normal, 0, 500),
        );
        assert_eq!(q.expire(100), [a]);
        assert_eq!(q.len(), 1);
        assert_eq!(q.leader(100), Some(b));
        assert_eq!(q.expire(1_000), [b]);
        assert!(q.is_empty() && q.leader(1_000).is_none());
    }
}
