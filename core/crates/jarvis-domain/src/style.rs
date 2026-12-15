//! Style adaptation and truthful reporting (REQ-IDN-002, REQ-IDN-003).

/// How serious a message is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Routine information.
    Info,
    /// Something failed or needs attention.
    Error,
    /// A security matter.
    Critical,
}

/// Whether light humor may be added: only when the owner allows it, adaptation is on, and the
/// message is routine. Errors and security messages are always plain.
#[must_use]
pub fn humor_allowed(owner_enabled: bool, adaptation_on: bool, severity: Severity) -> bool {
    owner_enabled && adaptation_on && severity == Severity::Info
}

/// Adapts a message to the owner's style. Critical and error messages pass through unchanged
/// (direct, unambiguous); security messages are prefixed so they cannot be mistaken for chat.
#[must_use]
pub fn adapt(
    message: &str,
    severity: Severity,
    flourish: Option<&str>,
    owner_humor: bool,
    adaptation_on: bool,
) -> String {
    match severity {
        Severity::Critical => format!("SECURITY: {message}"),
        Severity::Error => message.to_owned(),
        Severity::Info => match flourish {
            Some(f) if humor_allowed(owner_humor, adaptation_on, severity) => {
                format!("{message} {f}")
            }
            _ => message.to_owned(),
        },
    }
}

/// What actually happened to a requested piece of work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Finished, with evidence (a state change or artifact reference).
    Done {
        /// Reference to the evidence.
        evidence: String,
    },
    /// Not done; a guess about what would happen.
    Estimate {
        /// The estimate.
        text: String,
    },
    /// Failed.
    Failed {
        /// Stable error code.
        code: String,
    },
    /// The capability does not exist or is down.
    Unavailable {
        /// Capability name.
        capability: String,
    },
}

/// Words the report for a status. `Done` without evidence is reported as an error: success is
/// never claimed without something to point at.
#[must_use]
pub fn report(s: &Status) -> String {
    match s {
        Status::Done { evidence } if !evidence.trim().is_empty() => {
            format!("Done. Evidence: {evidence}")
        }
        Status::Done { .. } => {
            "I cannot confirm this was done: no evidence was recorded.".to_owned()
        }
        Status::Estimate { text } => format!("Estimate, not a result: {text}"),
        Status::Failed { code } => {
            format!("It failed ({code}). Nothing was changed that I can confirm.")
        }
        Status::Unavailable { capability } => {
            format!("I cannot do this now: {capability} is unavailable.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn critical_messages_stay_direct_whatever_the_style() {
        let m = "Your device key was revoked.";
        assert_eq!(
            adapt(m, Severity::Critical, Some("😄"), true, true),
            "SECURITY: Your device key was revoked."
        );
        assert_eq!(adapt(m, Severity::Error, Some("😄"), true, true), m);
        assert_eq!(
            adapt(
                "Timer set.",
                Severity::Info,
                Some("(tick tock)"),
                true,
                true
            ),
            "Timer set. (tick tock)"
        );
        assert_eq!(
            adapt(
                "Timer set.",
                Severity::Info,
                Some("(tick tock)"),
                true,
                false
            ),
            "Timer set.",
            "adaptation off"
        );
        assert_eq!(
            adapt(
                "Timer set.",
                Severity::Info,
                Some("(tick tock)"),
                false,
                true
            ),
            "Timer set.",
            "owner has not allowed humor"
        );
    }

    #[test]
    fn failures_are_never_reported_as_success() {
        assert!(
            report(&Status::Failed {
                code: "tool.timeout".into()
            })
            .starts_with("It failed")
        );
        assert!(
            !report(&Status::Done {
                evidence: String::new()
            })
            .starts_with("Done")
        );
        assert!(
            report(&Status::Done {
                evidence: "file:notes/a.txt sha256=ab12".into()
            })
            .starts_with("Done. Evidence")
        );
        assert!(
            report(&Status::Estimate {
                text: "about 3 minutes".into()
            })
            .starts_with("Estimate")
        );
        assert!(
            report(&Status::Unavailable {
                capability: "nim".into()
            })
            .contains("unavailable")
        );
    }
}
