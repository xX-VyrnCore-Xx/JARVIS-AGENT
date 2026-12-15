//! Deterministic default-deny authorization (REQ-SEC-001, REQ-IAM-003).
//!
//! Evaluation never consults a model and never fails open: no matching rule means deny, any explicit
//! deny overrides every allow, and a revoked or unknown principal is denied before rules are read.

/// Effect of a policy rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Permit the action.
    Allow,
    /// Forbid the action (overrides every allow).
    Deny,
}

/// Why a decision was reached; stable codes for audit and clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// At least one allow rule matched and no deny rule did.
    Allow,
    /// An explicit deny rule matched.
    DenyExplicit,
    /// No rule matched (default deny).
    DenyDefault,
    /// The principal is unknown or revoked.
    DenyPrincipal,
}

impl Decision {
    /// True only for [`Decision::Allow`].
    #[must_use]
    pub const fn is_allowed(self) -> bool {
        matches!(self, Self::Allow)
    }
}

/// Evaluates the effects of the rules that matched one `(principal, action)` pair.
#[must_use]
pub fn evaluate(principal_active: bool, matching: &[Effect]) -> Decision {
    if !principal_active {
        return Decision::DenyPrincipal;
    }
    if matching.contains(&Effect::Deny) {
        return Decision::DenyExplicit;
    }
    if matching.contains(&Effect::Allow) {
        return Decision::Allow;
    }
    Decision::DenyDefault
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_deny() {
        assert_eq!(evaluate(true, &[]), Decision::DenyDefault);
    }

    #[test]
    fn allow_requires_active_principal() {
        assert_eq!(evaluate(true, &[Effect::Allow]), Decision::Allow);
        assert_eq!(evaluate(false, &[Effect::Allow]), Decision::DenyPrincipal);
    }

    #[test]
    fn deny_overrides_allow_in_any_order() {
        assert_eq!(
            evaluate(true, &[Effect::Allow, Effect::Deny]),
            Decision::DenyExplicit
        );
        assert_eq!(
            evaluate(true, &[Effect::Deny, Effect::Allow]),
            Decision::DenyExplicit
        );
    }

    #[test]
    fn only_allow_is_allowed() {
        for d in [
            Decision::DenyExplicit,
            Decision::DenyDefault,
            Decision::DenyPrincipal,
        ] {
            assert!(!d.is_allowed());
        }
        assert!(Decision::Allow.is_allowed());
    }
}
