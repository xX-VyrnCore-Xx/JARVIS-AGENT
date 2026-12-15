//! Retry timing (REQ-EXE-005): capped exponential backoff with deterministic jitter, bounded by a deadline.
//!
//! Pure functions: the same task and attempt always get the same delay, so a replay or a test sees
//! exactly what production saw, and no clock is read here.

use std::time::Duration;

/// First retry delay.
pub const BASE: Duration = Duration::from_secs(1);
/// No delay ever exceeds this, whatever the attempt number.
pub const CAP: Duration = Duration::from_secs(60);

/// Delay before the next attempt after `attempts` attempts have failed (`attempts >= 1`).
/// `salt` (the task id bytes) spreads tasks that failed together by up to 25 % without randomness.
#[must_use]
pub fn backoff(attempts: u32, salt: u64) -> Duration {
    let exp = attempts.saturating_sub(1).min(16);
    let raw = BASE.saturating_mul(1u32 << exp).min(CAP);
    let jitter_ms = (raw.as_millis() as u64 / 4).max(1);
    let j = salt.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(17) % jitter_ms;
    (raw + Duration::from_millis(j)).min(CAP)
}

/// What to do with a transient failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Try again after this delay.
    RetryAfter(Duration),
    /// Attempts are exhausted.
    GiveUpExhausted,
    /// The next attempt could not start before the deadline.
    GiveUpDeadline,
}

/// Decides after a transient failure. `until_deadline` is the time left before the task's deadline
/// (`None` = no deadline; zero = already passed).
#[must_use]
pub fn decide(
    attempts: u32,
    max_attempts: u32,
    until_deadline: Option<Duration>,
    salt: u64,
) -> Next {
    if attempts >= max_attempts {
        return Next::GiveUpExhausted;
    }
    let delay = backoff(attempts, salt);
    match until_deadline {
        Some(left) if left <= delay => Next::GiveUpDeadline,
        _ => Next::RetryAfter(delay),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_grows_then_stays_at_the_cap() {
        let d: Vec<_> = (1..=10).map(|n| backoff(n, 7)).collect();
        assert!(d.windows(2).all(|w| w[0] <= w[1]), "{d:?}");
        assert!(d[0] >= BASE && d[0] < Duration::from_millis(1300));
        assert!(d[3] >= Duration::from_secs(8));
        assert!(d.iter().all(|x| *x <= CAP));
        assert_eq!(backoff(40, 7), backoff(17, 7).max(backoff(40, 7)));
        assert!(backoff(1_000_000, 3) <= CAP);
    }

    #[test]
    fn jitter_is_deterministic_and_spreads_tasks() {
        assert_eq!(backoff(3, 11), backoff(3, 11));
        let set: std::collections::HashSet<_> = (0..20u64).map(|s| backoff(3, s)).collect();
        assert!(set.len() > 5);
    }

    #[test]
    fn the_deadline_and_the_cap_on_attempts_end_the_retries() {
        assert!(matches!(decide(1, 3, None, 1), Next::RetryAfter(_)));
        assert_eq!(decide(3, 3, None, 1), Next::GiveUpExhausted);
        assert_eq!(decide(1, 3, Some(Duration::ZERO), 1), Next::GiveUpDeadline);
        assert_eq!(
            decide(1, 3, Some(Duration::from_millis(500)), 1),
            Next::GiveUpDeadline,
            "the retry would start after the deadline"
        );
        assert!(matches!(
            decide(1, 3, Some(Duration::from_secs(30)), 1),
            Next::RetryAfter(_)
        ));
    }
}
