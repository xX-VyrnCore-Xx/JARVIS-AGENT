//! Plans as validated DAGs (REQ-PLAN-001..003): structure checks, a deterministic execution order,
//! per-node consent digests bound to plan id and revision, and replanning that keeps what already
//! happened. Pure: no I/O, no clock.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use crate::tool::{self, Risk, ToolError};

/// One step: a typed tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// Unique within the plan.
    pub id: String,
    /// Tool name from the manifest registry.
    pub tool: String,
    /// Typed arguments.
    pub args: Vec<(String, String)>,
    /// Nodes that must succeed first.
    pub depends_on: Vec<String>,
    /// What must hold before running (human-readable, shown at approval).
    pub precondition: String,
    /// What the step is expected to change.
    pub expected_effect: String,
    /// Rough resource estimate, bytes touched.
    pub estimated_bytes: u64,
    /// What shows it worked, taken from the tool manifest.
    pub verification: String,
    /// How a human could undo it; empty means "no automatic way".
    pub compensation_hint: String,
}

/// A plan version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Goal this plan serves.
    pub goal_id: String,
    /// Plan id.
    pub plan_id: String,
    /// Increases on every replan.
    pub revision: u32,
    /// Steps.
    pub nodes: Vec<Node>,
}

/// Why a plan is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    /// No steps, or too many.
    #[error("a plan needs between 1 and 64 steps")]
    Size,
    /// Two steps share an id.
    #[error("duplicate step id {0}")]
    DuplicateId(String),
    /// A dependency names a step that is not in the plan.
    #[error("step {0} depends on missing step {1}")]
    MissingDependency(String, String),
    /// The dependencies form a cycle.
    #[error("the plan contains a dependency cycle")]
    Cycle,
    /// A step failed the tool schema.
    #[error("step {0}: {1}")]
    Tool(String, ToolError),
}

/// Checks structure and every step against its tool manifest, before anything is dispatched.
pub fn validate(p: &Plan) -> Result<Vec<String>, PlanError> {
    if p.nodes.is_empty() || p.nodes.len() > 64 {
        return Err(PlanError::Size);
    }
    let mut ids = BTreeSet::new();
    for n in &p.nodes {
        if !ids.insert(n.id.as_str()) {
            return Err(PlanError::DuplicateId(n.id.clone()));
        }
    }
    for n in &p.nodes {
        for d in &n.depends_on {
            if !ids.contains(d.as_str()) {
                return Err(PlanError::MissingDependency(n.id.clone(), d.clone()));
            }
        }
        let m = tool::manifest(&n.tool)
            .ok_or_else(|| PlanError::Tool(n.id.clone(), ToolError::UnknownTool))?;
        tool::validate(m, &n.args).map_err(|e| PlanError::Tool(n.id.clone(), e))?;
    }
    order(p)
}

/// Kahn's algorithm with the plan order as tie-break, so the result is deterministic.
fn order(p: &Plan) -> Result<Vec<String>, PlanError> {
    let mut indeg: BTreeMap<&str, usize> = p
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.depends_on.len()))
        .collect();
    let mut out = Vec::new();
    while out.len() < p.nodes.len() {
        let next = p
            .nodes
            .iter()
            .find(|n| indeg.get(n.id.as_str()) == Some(&0) && !out.contains(&n.id));
        let Some(n) = next else {
            return Err(PlanError::Cycle);
        };
        out.push(n.id.clone());
        for m in &p.nodes {
            if m.depends_on.contains(&n.id)
                && let Some(c) = indeg.get_mut(m.id.as_str())
            {
                *c -= 1;
            }
        }
    }
    Ok(out)
}

/// The consent a node needs: its digest binds plan id, revision, node id, tool and exact arguments,
/// so any change after approval (a replan, an edited argument) yields a different digest.
#[must_use]
pub fn consent_digest(p: &Plan, n: &Node) -> [u8; 32] {
    let mut h = Sha256::new();
    for part in [
        p.plan_id.as_bytes(),
        &p.revision.to_be_bytes(),
        n.id.as_bytes(),
        n.tool.as_bytes(),
        &tool::canonical_args(&n.args),
    ] {
        h.update(u64::try_from(part.len()).unwrap_or(u64::MAX).to_be_bytes());
        h.update(part);
    }
    h.finalize().into()
}

/// Risk of a node from its manifest only; a model's own label never enters (REQ-EXS-001).
#[must_use]
pub fn node_risk(n: &Node) -> Risk {
    tool::manifest(&n.tool).map_or(Risk::High, |m| m.risk)
}

/// Outcome of a node so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Finished with the postcondition verified.
    Succeeded,
    /// Failed; its descendants cannot run.
    Failed,
}

/// Nodes that may start now: not finished, every dependency succeeded.
#[must_use]
pub fn ready(p: &Plan, done: &BTreeMap<String, Outcome>) -> Vec<String> {
    p.nodes
        .iter()
        .filter(|n| {
            !done.contains_key(&n.id)
                && n.depends_on
                    .iter()
                    .all(|d| done.get(d) == Some(&Outcome::Succeeded))
        })
        .map(|n| n.id.clone())
        .collect()
}

/// New revision after a failure or changed evidence: `replacements` replace the failed node and its
/// descendants; every other node (above all the succeeded ones) is carried over untouched, so
/// completed effects are never repeated and their consent digests only change through the revision.
pub fn replan(
    p: &Plan,
    done: &BTreeMap<String, Outcome>,
    failed: &str,
    replacements: Vec<Node>,
) -> Result<Plan, PlanError> {
    let mut stale: BTreeSet<String> = BTreeSet::from([failed.to_owned()]);
    loop {
        let before = stale.len();
        for n in &p.nodes {
            if n.depends_on.iter().any(|d| stale.contains(d)) {
                stale.insert(n.id.clone());
            }
        }
        if stale.len() == before {
            break;
        }
    }
    let mut nodes: Vec<Node> = p
        .nodes
        .iter()
        .filter(|n| !stale.contains(&n.id) || done.get(&n.id) == Some(&Outcome::Succeeded))
        .cloned()
        .collect();
    nodes.extend(replacements);
    let next = Plan {
        goal_id: p.goal_id.clone(),
        plan_id: p.plan_id.clone(),
        revision: p.revision + 1,
        nodes,
    };
    validate(&next)?;
    Ok(next)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn n(id: &str, deps: &[&str]) -> Node {
        Node {
            id: id.into(),
            tool: "fs.read".into(),
            args: vec![("path".into(), format!("{id}.txt"))],
            depends_on: deps.iter().map(|d| (*d).into()).collect(),
            precondition: String::new(),
            expected_effect: "none".into(),
            estimated_bytes: 10,
            verification: "none".into(),
            compensation_hint: String::new(),
        }
    }
    fn plan(nodes: Vec<Node>) -> Plan {
        Plan {
            goal_id: "g".into(),
            plan_id: "p".into(),
            revision: 1,
            nodes,
        }
    }

    #[test]
    fn cycles_missing_dependencies_duplicates_and_bad_steps_are_rejected() {
        assert_eq!(
            validate(&plan(vec![n("a", &["b"]), n("b", &["a"])])),
            Err(PlanError::Cycle)
        );
        assert_eq!(validate(&plan(vec![n("a", &["a"])])), Err(PlanError::Cycle));
        assert!(matches!(
            validate(&plan(vec![n("a", &["zzz"])])),
            Err(PlanError::MissingDependency(..))
        ));
        assert!(matches!(
            validate(&plan(vec![n("a", &[]), n("a", &[])])),
            Err(PlanError::DuplicateId(_))
        ));
        assert_eq!(validate(&plan(vec![])), Err(PlanError::Size));
        let mut bad = n("a", &[]);
        bad.tool = "rm.rf".into();
        assert!(matches!(
            validate(&plan(vec![bad])),
            Err(PlanError::Tool(..))
        ));
        let mut bad = n("a", &[]);
        bad.args.push(("mode".into(), "777".into()));
        assert!(matches!(
            validate(&plan(vec![bad])),
            Err(PlanError::Tool(..))
        ));
    }

    #[test]
    fn order_is_deterministic_and_respects_dependencies() {
        let p = plan(vec![n("c", &["a", "b"]), n("a", &[]), n("b", &["a"])]);
        assert_eq!(validate(&p).unwrap(), ["a", "b", "c"]);
        assert_eq!(validate(&p).unwrap(), validate(&p).unwrap());
    }

    #[test]
    fn any_change_after_approval_changes_the_consent_digest() {
        let p = plan(vec![n("a", &[])]);
        let d = consent_digest(&p, &p.nodes[0]);
        let mut q = p.clone();
        q.revision = 2;
        assert_ne!(
            d,
            consent_digest(&q, &q.nodes[0]),
            "replanning invalidates consent"
        );
        let mut r = p.clone();
        r.nodes[0].args[0].1 = "other.txt".into();
        assert_ne!(
            d,
            consent_digest(&r, &r.nodes[0]),
            "edited argument invalidates consent"
        );
        let mut s = p.clone();
        s.plan_id = "p2".into();
        assert_ne!(d, consent_digest(&s, &s.nodes[0]));
        assert_eq!(d, consent_digest(&p, &p.nodes[0]));
    }

    #[test]
    fn a_failed_branch_is_replanned_without_repeating_completed_siblings() {
        let p = plan(vec![
            n("a", &[]),
            n("b", &["a"]),
            n("sib", &["a"]),
            n("c", &["b"]),
        ]);
        let done = BTreeMap::from([
            ("a".to_owned(), Outcome::Succeeded),
            ("sib".to_owned(), Outcome::Succeeded),
            ("b".to_owned(), Outcome::Failed),
        ]);
        assert_eq!(
            ready(&p, &done),
            Vec::<String>::new(),
            "c is blocked by the failed b"
        );
        let next = replan(&p, &done, "b", vec![n("b2", &["a"]), n("c2", &["b2"])]).unwrap();
        assert_eq!(next.revision, 2);
        let ids: Vec<&str> = next.nodes.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(
            ids,
            ["a", "sib", "b2", "c2"],
            "failed b and its descendant c are replaced; a and sib are kept"
        );
        assert_eq!(
            ready(&next, &done),
            ["b2"],
            "only the new branch is left to run; sib is not repeated"
        );
    }

    #[test]
    fn risk_comes_from_the_manifest_not_from_the_plan() {
        let mut w = n("w", &[]);
        w.tool = "fs.write".into();
        w.args = vec![
            ("path".into(), "x".into()),
            ("content".into(), "y".into()),
            ("expected".into(), "absent".into()),
        ];
        assert_eq!(node_risk(&w), Risk::Medium);
        assert_eq!(node_risk(&n("r", &[])), Risk::Low);
    }
}
