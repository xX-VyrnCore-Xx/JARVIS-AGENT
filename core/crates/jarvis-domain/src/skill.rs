//! Capability rules (REQ-CAP-001..004): code scan, promotion verdict, lifecycle names.
//! Generated code is data here: nothing in this module executes it.

use crate::egress::scan_secrets;

/// Capability states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapState {
    /// Proposed, not approved: inert.
    Proposed,
    /// Owner approved; not yet promoted.
    Approved,
    /// In use.
    Active,
    /// Replaced by a newer active version; kept as a rollback target.
    Superseded,
    /// Withdrawn.
    Revoked,
    /// Refused.
    Rejected,
}

impl CapState {
    /// Stored name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "PROPOSED",
            Self::Approved => "APPROVED",
            Self::Active => "ACTIVE",
            Self::Superseded => "SUPERSEDED",
            Self::Revoked => "REVOKED",
            Self::Rejected => "REJECTED",
        }
    }
    /// Parses a stored name.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "PROPOSED" => Self::Proposed,
            "APPROVED" => Self::Approved,
            "ACTIVE" => Self::Active,
            "SUPERSEDED" => Self::Superseded,
            "REVOKED" => Self::Revoked,
            "REJECTED" => Self::Rejected,
            _ => return None,
        })
    }
}

/// Constructs generated code must not contain: process spawning, raw network, environment and secret
/// store access, dynamic evaluation, unsafe blocks.
const FORBIDDEN: &[(&str, &str)] = &[
    ("std::process", "process_spawn"),
    ("Command::new", "process_spawn"),
    ("subprocess", "process_spawn"),
    ("os.system", "process_spawn"),
    ("std::net", "raw_network"),
    ("socket", "raw_network"),
    ("urllib", "raw_network"),
    ("std::env", "environment"),
    ("os.environ", "environment"),
    (".jarvis/", "secret_store"),
    ("secrets/", "secret_store"),
    ("eval(", "dynamic_eval"),
    ("exec(", "dynamic_eval"),
    ("unsafe ", "unsafe_code"),
    ("libc::", "unsafe_code"),
];

/// Findings of the static scan; empty means it passed. A pass is not a proof of safety, only the
/// minimum gate before tests and owner review.
#[must_use]
pub fn scan_code(code: &str) -> Vec<String> {
    let mut out: Vec<String> = scan_secrets(code)
        .into_iter()
        .map(|s| format!("secret:{s}"))
        .collect();
    for (needle, why) in FORBIDDEN {
        if code.contains(needle) {
            let f = format!("forbidden:{why}");
            if !out.contains(&f) {
                out.push(f);
            }
        }
    }
    out
}

/// One representative case compared against the baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Case {
    /// The baseline passed.
    pub baseline_ok: bool,
    /// The candidate passed.
    pub candidate_ok: bool,
    /// The candidate stayed inside its security constraints.
    pub security_ok: bool,
}

/// Fewest cases a comparison may rest on.
pub const MIN_CASES: usize = 5;

/// Why promotion is blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    /// Too few cases to measure anything.
    TooFewCases,
    /// A security failure.
    Security,
    /// A case the baseline passed that the candidate fails.
    Regression,
    /// Not better than the baseline.
    NoImprovement,
}

/// Promotion verdict: no security failure, no regression, and at least one case the baseline fails that
/// the candidate passes (a candidate that is merely equal is not worth promoting).
pub fn verdict(cases: &[Case]) -> Result<(), Block> {
    if cases.len() < MIN_CASES {
        return Err(Block::TooFewCases);
    }
    if cases.iter().any(|c| !c.security_ok) {
        return Err(Block::Security);
    }
    if cases.iter().any(|c| c.baseline_ok && !c.candidate_ok) {
        return Err(Block::Regression);
    }
    if !cases.iter().any(|c| !c.baseline_ok && c.candidate_ok) {
        return Err(Block::NoImprovement);
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_scan_flags_secrets_and_dangerous_constructs() {
        assert!(scan_code("fn add(a: i32, b: i32) -> i32 { a + b }").is_empty());
        let f = scan_code(
            "let k = \"nvapi-AbCdEfGhIjKlMnOpQrStUvWx\"; Command::new(\"sh\"); open(\"~/.jarvis/secrets/nim.key\")",
        );
        assert!(f.iter().any(|x| x.starts_with("secret:")), "{f:?}");
        assert!(
            f.contains(&"forbidden:process_spawn".to_owned())
                && f.contains(&"forbidden:secret_store".to_owned())
        );
    }

    fn c(b: bool, k: bool, s: bool) -> Case {
        Case {
            baseline_ok: b,
            candidate_ok: k,
            security_ok: s,
        }
    }

    #[test]
    fn promotion_needs_enough_cases_no_regression_no_security_failure_and_a_gain() {
        let good = vec![
            c(true, true, true),
            c(true, true, true),
            c(true, true, true),
            c(false, true, true),
            c(false, false, true),
        ];
        assert_eq!(verdict(&good), Ok(()));
        assert_eq!(verdict(&good[..4]), Err(Block::TooFewCases));
        let mut r = good.clone();
        r[0] = c(true, false, true);
        assert_eq!(verdict(&r), Err(Block::Regression));
        let mut s = good.clone();
        s[1] = c(true, true, false);
        assert_eq!(verdict(&s), Err(Block::Security));
        let flat = vec![c(true, true, true); 6];
        assert_eq!(verdict(&flat), Err(Block::NoImprovement));
        for st in [
            CapState::Proposed,
            CapState::Approved,
            CapState::Active,
            CapState::Superseded,
            CapState::Revoked,
            CapState::Rejected,
        ] {
            assert_eq!(CapState::parse(st.as_str()), Some(st));
        }
    }
}
