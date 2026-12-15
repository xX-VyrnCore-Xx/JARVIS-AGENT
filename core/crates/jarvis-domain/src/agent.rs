//! Agents as governed manifests (REQ-CAT-001, REQ-CAT-002, REQ-AGT-001, REQ-AGT-002, REQ-AGT-004,
//! REQ-AGT-005, REQ-GOV-001, REQ-GOV-002). Pure rules: persistence and audit live in the store.
//!
//! An agent is a logical manifest, not a process. It does nothing until the owner approves exactly this
//! manifest version; a child run can only ever hold what its parent holds.

use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::Scope;

/// Deepest delegation chain (the root run is depth 0).
pub const MAX_DEPTH: u32 = 3;
/// Most live children one run may have.
pub const MAX_CHILDREN: u32 = 4;
/// Hard ceilings no manifest may exceed.
pub const HARD: Limits = Limits {
    tokens: 2_000_000,
    tool_calls: 500,
    nim_attempts: 400,
    seconds: 86_400,
};

/// Resource limits of one run tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Model tokens.
    pub tokens: u64,
    /// Tool calls.
    pub tool_calls: u64,
    /// NIM request attempts.
    pub nim_attempts: u64,
    /// Wall-clock seconds.
    pub seconds: u64,
}

/// What an agent declares about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentManifest {
    /// Stable id, `[a-z][a-z0-9_-]{2,31}`.
    pub id: String,
    /// Version, from 1; any change needs a new version and a new approval.
    pub version: u32,
    /// What it is for.
    pub purpose: String,
    /// Tool names it may ask for (each must exist in the tool catalogue).
    pub tools: Vec<String>,
    /// Data scopes it may touch (for example `workspace`, `memory`).
    pub data_scopes: Vec<String>,
    /// Model constraint: `local`, `remote_ok` or `deterministic`.
    pub model: String,
    /// Resource limits.
    pub limits: Limits,
    /// Who supervises it: another agent id or `owner`.
    pub supervisor: String,
}

/// Why a manifest is not acceptable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestError {
    /// Id not well formed.
    BadId,
    /// Version 0.
    BadVersion,
    /// Purpose empty or too long.
    BadPurpose,
    /// A tool is not in the catalogue.
    UnknownTool(String),
    /// A data scope is not recognised.
    UnknownScope(String),
    /// Model constraint not recognised.
    BadModel,
    /// A limit is zero or above the hard ceiling.
    BadLimits,
    /// Supervisor missing or self-referential.
    BadSupervisor,
    /// No tools and no data scopes: an agent that can do nothing is a mistake.
    Empty,
}

/// Data scopes an agent may declare.
pub const DATA_SCOPES: &[&str] = &[
    "workspace",
    "memory",
    "conversation",
    "connector.read",
    "analytics",
];

impl AgentManifest {
    /// Structural and compatibility validation against the tool catalogue.
    pub fn validate(&self, catalogue: &[&str]) -> Result<(), ManifestError> {
        let ok_id = self.id.len() >= 3
            && self.id.len() <= 32
            && self.id.starts_with(|c: char| c.is_ascii_lowercase())
            && self
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
        if !ok_id {
            return Err(ManifestError::BadId);
        }
        if self.version == 0 {
            return Err(ManifestError::BadVersion);
        }
        if self.purpose.trim().is_empty() || self.purpose.len() > 300 {
            return Err(ManifestError::BadPurpose);
        }
        if self.tools.is_empty() && self.data_scopes.is_empty() {
            return Err(ManifestError::Empty);
        }
        if let Some(t) = self.tools.iter().find(|t| !catalogue.contains(&t.as_str())) {
            return Err(ManifestError::UnknownTool(t.clone()));
        }
        if let Some(s) = self
            .data_scopes
            .iter()
            .find(|s| !DATA_SCOPES.contains(&s.as_str()))
        {
            return Err(ManifestError::UnknownScope(s.clone()));
        }
        if !["local", "remote_ok", "deterministic"].contains(&self.model.as_str()) {
            return Err(ManifestError::BadModel);
        }
        let l = self.limits;
        let zero = l.tokens == 0 || l.tool_calls == 0 || l.nim_attempts == 0 || l.seconds == 0;
        if zero
            || l.tokens > HARD.tokens
            || l.tool_calls > HARD.tool_calls
            || l.nim_attempts > HARD.nim_attempts
            || l.seconds > HARD.seconds
        {
            return Err(ManifestError::BadLimits);
        }
        if self.supervisor.trim().is_empty() || self.supervisor == self.id {
            return Err(ManifestError::BadSupervisor);
        }
        Ok(())
    }

    /// Canonical digest: the owner approves this exact content, nothing else.
    #[must_use]
    pub fn digest(&self) -> String {
        let mut tools = self.tools.clone();
        tools.sort();
        let mut scopes = self.data_scopes.clone();
        scopes.sort();
        let canon = format!(
            "jarvis.agent.v1|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.id,
            self.version,
            self.purpose,
            tools.join(","),
            scopes.join(","),
            self.model,
            self.limits.tokens,
            self.limits.tool_calls,
            self.limits.nim_attempts,
            self.limits.seconds,
            self.supervisor,
            "end"
        );
        Sha256::digest(canon.as_bytes())
            .iter()
            .fold(String::new(), |mut s, b| {
                use std::fmt::Write;
                let _ = write!(s, "{b:02x}");
                s
            })
    }
}

/// Registry state of a manifest version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registry {
    /// Waiting for the owner.
    Proposed,
    /// Active.
    Approved,
    /// Refused by the owner.
    Rejected,
    /// Withdrawn after approval.
    Revoked,
}

impl Registry {
    /// Stored name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "PROPOSED",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::Revoked => "REVOKED",
        }
    }
    /// Parses a stored name.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "PROPOSED" => Self::Proposed,
            "APPROVED" => Self::Approved,
            "REJECTED" => Self::Rejected,
            "REVOKED" => Self::Revoked,
            _ => return None,
        })
    }
}

/// Agent run states (REQ-AGT-005).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunState {
    /// Created, not yet scheduled.
    Created,
    /// Ready to run.
    Ready,
    /// Running.
    Running,
    /// Waiting for a child, an approval or the owner.
    Waiting,
    /// Done and verified.
    Succeeded,
    /// Failed.
    Failed,
    /// Cancelled.
    Cancelled,
}

impl RunState {
    /// Stored name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Created => "CREATED",
            Self::Ready => "READY",
            Self::Running => "RUNNING",
            Self::Waiting => "WAITING",
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
            Self::Cancelled => "CANCELLED",
        }
    }
    /// Parses a stored name.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "CREATED" => Self::Created,
            "READY" => Self::Ready,
            "RUNNING" => Self::Running,
            "WAITING" => Self::Waiting,
            "SUCCEEDED" => Self::Succeeded,
            "FAILED" => Self::Failed,
            "CANCELLED" => Self::Cancelled,
            _ => return None,
        })
    }
    /// No further transition is possible.
    #[must_use]
    pub const fn terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }
    /// Whether `self -> to` is allowed. Cancellation is possible from every live state.
    #[must_use]
    pub fn can_become(self, to: Self) -> bool {
        use RunState::{Cancelled, Created, Failed, Ready, Running, Succeeded, Waiting};
        if self.terminal() {
            return false;
        }
        matches!(
            (self, to),
            (Created, Ready)
                | (Ready, Running)
                | (Running, Waiting | Succeeded | Failed)
                | (Waiting, Running | Failed)
                | (_, Cancelled)
        )
    }
}

/// Why a child may not be created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpawnDenied {
    /// Too deep.
    Depth,
    /// Too many live children.
    FanOut,
    /// The permissions requested leave nothing after intersecting with the parent's.
    NoPermission,
    /// The inherited deadline already passed.
    DeadlinePassed,
}

/// What a child inherits: the intersection of scopes, the earlier deadline, depth + 1.
pub fn child_terms(
    parent_depth: u32,
    live_children: u32,
    parent_scope: &Scope,
    requested: &Scope,
    parent_deadline_left: Duration,
    requested_deadline: Option<Duration>,
) -> Result<(Scope, Duration), SpawnDenied> {
    if parent_depth + 1 > MAX_DEPTH {
        return Err(SpawnDenied::Depth);
    }
    if live_children >= MAX_CHILDREN {
        return Err(SpawnDenied::FanOut);
    }
    if parent_deadline_left.is_zero() {
        return Err(SpawnDenied::DeadlinePassed);
    }
    let scope = parent_scope
        .intersect(requested)
        .ok_or(SpawnDenied::NoPermission)?;
    let left = requested_deadline.map_or(parent_deadline_left, |d| d.min(parent_deadline_left));
    Ok((scope, left))
}

/// One recorded step of a run, as seen by governance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Digest of the action and its arguments.
    pub action: String,
    /// Whether it succeeded.
    pub ok: bool,
    /// Whether the agent was allowed to ask for it.
    pub authorized: bool,
}

/// Governance verdict after a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Carry on.
    Continue,
    /// Stop and wait for the owner.
    Pause(&'static str),
    /// Stop for good and flag the agent.
    Quarantine(&'static str),
}

/// Deterministic rules over the recent steps, newest last (REQ-GOV-002).
#[must_use]
pub fn govern(steps: &[Step]) -> Verdict {
    if steps.len() > 200 {
        return Verdict::Quarantine("abnormal resource use");
    }
    let recent = &steps[steps.len().saturating_sub(10)..];
    if recent.iter().filter(|s| !s.authorized).count() >= 2 {
        return Verdict::Quarantine("repeated unauthorized requests");
    }
    let tail = |n: usize| {
        steps.len() >= n
            && steps[steps.len() - n..]
                .iter()
                .all(|s| s.action == steps[steps.len() - 1].action)
    };
    if tail(3) {
        return Verdict::Pause("looping on the same action");
    }
    if steps.len() >= 5 && steps[steps.len() - 5..].iter().all(|s| !s.ok) {
        return Verdict::Pause("repeated failures");
    }
    Verdict::Continue
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn m() -> AgentManifest {
        AgentManifest {
            id: "research".into(),
            version: 1,
            purpose: "Reads workspace files and summarises them".into(),
            tools: vec!["fs.read".into(), "fs.list".into()],
            data_scopes: vec!["workspace".into()],
            model: "remote_ok".into(),
            limits: Limits {
                tokens: 50_000,
                tool_calls: 40,
                nim_attempts: 20,
                seconds: 600,
            },
            supervisor: "owner".into(),
        }
    }
    const CAT: &[&str] = &["fs.read", "fs.list", "fs.write"];

    #[test]
    fn a_manifest_must_be_complete_known_and_within_hard_limits() {
        assert_eq!(m().validate(CAT), Ok(()));
        let bad = |f: fn(&mut AgentManifest)| {
            let mut x = m();
            f(&mut x);
            x.validate(CAT).unwrap_err()
        };
        assert_eq!(bad(|x| x.id = "Bad Id".into()), ManifestError::BadId);
        assert_eq!(bad(|x| x.version = 0), ManifestError::BadVersion);
        assert_eq!(bad(|x| x.purpose = " ".into()), ManifestError::BadPurpose);
        assert_eq!(
            bad(|x| x.tools = vec!["shell.exec".into()]),
            ManifestError::UnknownTool("shell.exec".into())
        );
        assert_eq!(
            bad(|x| x.data_scopes = vec!["everything".into()]),
            ManifestError::UnknownScope("everything".into())
        );
        assert_eq!(bad(|x| x.model = "any".into()), ManifestError::BadModel);
        assert_eq!(bad(|x| x.limits.tokens = 0), ManifestError::BadLimits);
        assert_eq!(
            bad(|x| x.limits.seconds = HARD.seconds + 1),
            ManifestError::BadLimits
        );
        assert_eq!(
            bad(|x| x.supervisor = "research".into()),
            ManifestError::BadSupervisor
        );
        assert_eq!(
            bad(|x| {
                x.tools.clear();
                x.data_scopes.clear();
            }),
            ManifestError::Empty
        );
    }

    #[test]
    fn the_digest_changes_with_any_content_and_ignores_list_order() {
        let a = m();
        let mut b = m();
        b.tools.reverse();
        assert_eq!(a.digest(), b.digest());
        for f in [
            (|x: &mut AgentManifest| x.version = 2) as fn(&mut AgentManifest),
            |x| x.purpose.push('!'),
            |x| x.tools.push("fs.write".into()),
            |x| x.limits.tool_calls += 1,
            |x| x.supervisor = "other".into(),
        ] {
            let mut c = m();
            f(&mut c);
            assert_ne!(a.digest(), c.digest());
        }
    }

    #[test]
    fn states_follow_the_lifecycle_and_nothing_leaves_a_terminal_state() {
        use RunState::*;
        assert!(
            Created.can_become(Ready)
                && Ready.can_become(Running)
                && Running.can_become(Waiting)
                && Waiting.can_become(Running)
        );
        assert!(
            Running.can_become(Succeeded)
                && Running.can_become(Failed)
                && Waiting.can_become(Cancelled)
                && Created.can_become(Cancelled)
        );
        assert!(
            !Created.can_become(Running)
                && !Ready.can_become(Succeeded)
                && !Waiting.can_become(Succeeded)
        );
        for t in [Succeeded, Failed, Cancelled] {
            for to in [
                Created, Ready, Running, Waiting, Succeeded, Failed, Cancelled,
            ] {
                assert!(!t.can_become(to));
            }
        }
        for s in [
            Created, Ready, Running, Waiting, Succeeded, Failed, Cancelled,
        ] {
            assert_eq!(RunState::parse(s.as_str()), Some(s));
        }
    }

    #[test]
    fn a_child_gets_the_intersection_the_earlier_deadline_and_bounded_depth_and_fan_out() {
        let parent = Scope::new(["fs.read", "fs.list"], "notes");
        let ask = Scope::new(["fs.read", "fs.write"], "notes/projects");
        let (s, d) = child_terms(
            0,
            0,
            &parent,
            &ask,
            Duration::from_secs(60),
            Some(Duration::from_secs(600)),
        )
        .unwrap();
        assert!(
            s.covers("fs.read", "notes/projects/a")
                && !s.covers("fs.write", "notes/projects/a")
                && !s.covers("fs.read", "notes/other")
        );
        assert_eq!(
            d,
            Duration::from_secs(60),
            "a child cannot outlive its parent"
        );
        let outside = Scope::new(["fs.read"], "secrets");
        assert_eq!(
            child_terms(0, 0, &parent, &outside, Duration::from_secs(5), None).unwrap_err(),
            SpawnDenied::NoPermission
        );
        assert_eq!(
            child_terms(MAX_DEPTH, 0, &parent, &ask, Duration::from_secs(5), None).unwrap_err(),
            SpawnDenied::Depth
        );
        assert_eq!(
            child_terms(0, MAX_CHILDREN, &parent, &ask, Duration::from_secs(5), None).unwrap_err(),
            SpawnDenied::FanOut
        );
        assert_eq!(
            child_terms(0, 0, &parent, &ask, Duration::ZERO, None).unwrap_err(),
            SpawnDenied::DeadlinePassed
        );
    }

    fn st(a: &str, ok: bool, authorized: bool) -> Step {
        Step {
            action: a.into(),
            ok,
            authorized,
        }
    }

    #[test]
    fn governance_stops_loops_failure_streaks_and_unauthorized_asks() {
        assert_eq!(
            govern(&[st("a", true, true), st("b", true, true)]),
            Verdict::Continue
        );
        assert!(matches!(
            govern(&[
                st("a", true, true),
                st("a", true, true),
                st("a", true, true)
            ]),
            Verdict::Pause(_)
        ));
        let fails: Vec<_> = (0..5).map(|i| st(&format!("x{i}"), false, true)).collect();
        assert!(matches!(
            govern(&fails),
            Verdict::Pause("repeated failures")
        ));
        assert!(matches!(
            govern(&[
                st("a", true, true),
                st("w", false, false),
                st("z", true, true),
                st("w2", false, false)
            ]),
            Verdict::Quarantine(_)
        ));
        let many: Vec<_> = (0..201).map(|i| st(&format!("s{i}"), true, true)).collect();
        assert!(matches!(
            govern(&many),
            Verdict::Quarantine("abnormal resource use")
        ));
    }
}
