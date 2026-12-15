//! Runtime lifecycle (REQ-RUN-001). Transition table: docs/CONFLICTS.md C-009 (PROPOSED).

use jarvis_contracts::v1::{Connectivity, ErrorClass, RuntimePhase, Workload};

use crate::DomainError;

/// Process-wide runtime status: phase plus the two orthogonal status fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeStatus {
    /// Lifecycle phase.
    pub phase: RuntimePhase,
    /// Connectivity, independent of phase.
    pub connectivity: Connectivity,
    /// Workload, independent of phase.
    pub workload: Workload,
}

impl Default for RuntimeStatus {
    fn default() -> Self {
        Self {
            phase: RuntimePhase::Initializing,
            connectivity: Connectivity::Offline,
            workload: Workload::Idle,
        }
    }
}

const fn allowed(from: RuntimePhase) -> &'static [RuntimePhase] {
    use RuntimePhase::{
        Initializing, Maintenance, Ready, Recovering, SafeMode, ShuttingDown, Stopped, Suspended,
    };
    match from {
        Initializing => &[Ready, SafeMode, Recovering, ShuttingDown],
        Recovering => &[Ready, SafeMode, ShuttingDown],
        Ready => &[SafeMode, Maintenance, Recovering, Suspended, ShuttingDown],
        SafeMode => &[Ready, Recovering, Suspended, ShuttingDown],
        Maintenance => &[Ready, SafeMode, ShuttingDown],
        Suspended => &[Ready, SafeMode, ShuttingDown],
        ShuttingDown => &[Stopped],
        Stopped | RuntimePhase::Unspecified => &[],
    }
}

impl RuntimeStatus {
    /// Moves to `to`, rejecting transitions outside the table without changing state.
    pub fn transition(&mut self, to: RuntimePhase) -> Result<(), DomainError> {
        if allowed(self.phase).contains(&to) {
            self.phase = to;
            Ok(())
        } else {
            Err(DomainError {
                class: ErrorClass::Conflict,
                code: "runtime.invalid_transition",
                message: "phase transition is not allowed",
                retryable: false,
            })
        }
    }

    /// Whether the Core may dispatch new work (READY only; SAFE_MODE/SUSPENDED deny by default, REQ-SEC-001).
    #[must_use]
    pub fn accepts_work(&self) -> bool {
        self.phase == RuntimePhase::Ready
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const ALL: [RuntimePhase; 8] = [
        RuntimePhase::Initializing,
        RuntimePhase::Ready,
        RuntimePhase::SafeMode,
        RuntimePhase::Maintenance,
        RuntimePhase::Recovering,
        RuntimePhase::Suspended,
        RuntimePhase::ShuttingDown,
        RuntimePhase::Stopped,
    ];

    #[test]
    fn every_pair_matches_table_and_invalid_leaves_state_unchanged() {
        let mut checked = 0;
        for from in ALL {
            for to in ALL {
                let mut s = RuntimeStatus {
                    phase: from,
                    ..RuntimeStatus::default()
                };
                let r = s.transition(to);
                if allowed(from).contains(&to) {
                    r.unwrap();
                    assert_eq!(s.phase, to);
                } else {
                    assert_eq!(r.unwrap_err().code, "runtime.invalid_transition");
                    assert_eq!(s.phase, from);
                }
                checked += 1;
            }
        }
        assert_eq!(checked, 64);
    }

    #[test]
    fn stopped_is_terminal_and_shutdown_only_reaches_stopped() {
        assert!(allowed(RuntimePhase::Stopped).is_empty());
        assert_eq!(
            allowed(RuntimePhase::ShuttingDown),
            &[RuntimePhase::Stopped]
        );
    }

    #[test]
    fn active_offline_work_is_representable_and_only_ready_accepts_work() {
        let mut s = RuntimeStatus {
            workload: Workload::Active,
            connectivity: Connectivity::Offline,
            ..RuntimeStatus::default()
        };
        assert!(!s.accepts_work());
        s.transition(RuntimePhase::Ready).unwrap();
        assert!(s.accepts_work());
        assert_eq!(
            (s.connectivity, s.workload),
            (Connectivity::Offline, Workload::Active)
        );
        s.transition(RuntimePhase::SafeMode).unwrap();
        assert!(!s.accepts_work());
    }
}
