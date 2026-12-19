//! The orchestrator and its sub-agents (REQ-AGT-001, REQ-AGT-002, REQ-PLAN-002, REQ-PLAN-003).
//!
//! The orchestrator does no work itself. It takes a validated plan and hands each step to the sub-agent with the *least*
//! privilege that can still run it: a step is assignable only to an agent whose approved manifest lists that tool, and a
//! step that changes anything keeps its own owner approval whoever runs it. Agents here are manifests, not processes; the
//! rules are pure and deterministic, so the same plan always yields the same assignment.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::agent::{AgentManifest, Limits, MAX_CHILDREN};
use crate::plan::{self, Outcome, Plan};
use crate::tool::{self, Risk};

/// Id of the orchestrator manifest (supervised by the owner).
pub const ORCHESTRATOR: &str = "orchestrator";

const fn limits(tool_calls: u64, seconds: u64) -> Limits {
    Limits {
        tokens: 200_000,
        tool_calls,
        nim_attempts: 20,
        seconds,
    }
}

fn agent(id: &str, purpose: &str, tools: &[&str], scopes: &[&str]) -> AgentManifest {
    AgentManifest {
        id: id.to_owned(),
        version: 1,
        purpose: purpose.to_owned(),
        tools: tools.iter().map(|t| (*t).to_owned()).collect(),
        data_scopes: scopes.iter().map(|s| (*s).to_owned()).collect(),
        model: "deterministic".to_owned(),
        limits: limits(100, 900),
        supervisor: ORCHESTRATOR.to_owned(),
    }
}

/// The built-in roles. Each is proposed to the owner and does nothing until the owner approves its exact manifest.
#[must_use]
pub fn builtin_agents() -> Vec<AgentManifest> {
    let mut orchestrator = agent(
        ORCHESTRATOR,
        "Splits a goal into steps and assigns each step to the narrowest sub-agent; never acts on files itself",
        &[],
        &["conversation"],
    );
    orchestrator.supervisor = "owner".to_owned();
    vec![
        orchestrator,
        agent(
            "scout",
            "Looks around the workspace: lists, measures and searches files without changing anything",
            &["fs.list", "fs.stat", "fs.tree", "fs.search"],
            &["workspace"],
        ),
        agent(
            "reader",
            "Reads file contents inside the workspace without changing anything",
            &["fs.read"],
            &["workspace"],
        ),
        agent(
            "scribe",
            "Writes files in the workspace; every write still waits for the owner's approval of the exact change",
            &["fs.write"],
            &["workspace"],
        ),
        agent(
            "clerk",
            "Answers with the machine's clock and exact arithmetic; touches no file and no network",
            &["time.now", "calc.eval"],
            &["conversation"],
        ),
        agent(
            "forecaster",
            "Looks things up for the owner on registered public sources: weather, headlines, encyclopedia; changes nothing",
            &["weather.now", "news.headlines", "wiki.search", "web.search"],
            &["conversation"],
        ),
        agent(
            "devops",
            "Works on the owner's GitHub repositories: reads them and, with the owner's approval of each exact change, opens and closes issues and pull requests, merges, creates repositories",
            &[
                "github.repos.list",
                "github.issues.list",
                "github.pulls.list",
                "github.repo.create",
                "github.issue.create",
                "github.issue.comment",
                "github.issue.close",
                "github.pull.close",
                "github.pull.merge",
            ],
            &["conversation"],
        ),
        agent(
            "secretary",
            "Prepares calendar changes and mail drafts for the owner; nothing is sent and every change waits for approval",
            &[
                "calendar.event.create",
                "calendar.event.update",
                "calendar.event.delete",
                "gmail.draft.create",
                "gmail.draft.reply",
            ],
            &["connector.read"],
        ),
        agent(
            "gardener",
            "Keeps the workspace tidy: creates, moves and trashes folders and files, each with the owner's approval; nothing is deleted for good",
            &["fs.mkdir", "fs.move", "fs.delete"],
            &["workspace"],
        ),
        agent(
            "coder",
            "Reasons about software projects from the workspace and memory; has no tools of its own, so any file change goes through the scribe or gardener and shows its exact diff for approval",
            &[],
            &["workspace", "memory"],
        ),
        agent(
            "keeper",
            "Looks after the owner's memories: recalls and records them under the memory rules",
            &[],
            &["memory"],
        ),
    ]
}

fn step(id: &str, tool: &str, args: &[(&str, &str)]) -> plan::Node {
    plan::Node {
        id: id.to_owned(),
        tool: tool.to_owned(),
        args: args
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        depends_on: Vec::new(),
        precondition: String::new(),
        expected_effect: "none (read only)".to_owned(),
        estimated_bytes: 0,
        verification: "none".to_owned(),
        compensation_hint: String::new(),
    }
}

fn mentions(s: &str, words: &[&str]) -> bool {
    words.iter().any(|w| s.contains(w))
}

/// The text after the first of `markers`, trimmed of quotes and closing punctuation.
fn after(s: &str, markers: &[&str]) -> Option<String> {
    markers.iter().find_map(|m| {
        s.find(m).map(|i| {
            s[i + m.len()..]
                .trim()
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '.' | '?' | '!' | ','))
                .trim()
                .to_owned()
        })
    })
}

/// Turns a plain request into a read-only plan for the sub-agents (REQ-AGT-001), or `None` when the text is not one.
/// Fixed rules, no model: the clock, an overview of the workspace and a text search across it. Everything it can ask for is
/// read-only; anything that changes a file goes through the file proposal path with the owner's approval.
#[must_use]
pub fn delegation(text: &str) -> Option<Plan> {
    let lower = text.to_lowercase();
    let s = lower.trim();
    let mut nodes = Vec::new();
    if mentions(
        s,
        &[
            "che ore",
            "che ora",
            "che giorno",
            "data di oggi",
            "what time",
            "what day",
            "today's date",
            "current time",
        ],
    ) {
        nodes.push(step("clock", "time.now", &[]));
    }
    if mentions(
        s,
        &[
            "panoramica",
            "overview of the workspace",
            "overview of my workspace",
            "struttura della cartella di lavoro",
            "struttura del workspace",
            "workspace tree",
            "albero dei file",
        ],
    ) {
        nodes.push(step("tree", "fs.tree", &[("path", ".")]));
        nodes.push(step("top", "fs.list", &[("path", ".")]));
    } else if let Some(q) = after(
        s,
        &[
            "cerca nei file ",
            "cerca nel workspace ",
            "cerca nella cartella di lavoro ",
            "search the files for ",
            "search my files for ",
            "search the workspace for ",
            "search files for ",
        ],
    )
    .filter(|q| !q.is_empty() && q.len() <= 200)
    {
        nodes.push(step("find", "fs.search", &[("path", "."), ("query", &q)]));
    }
    if nodes.is_empty() {
        return None;
    }
    Some(Plan {
        goal_id: "chat".to_owned(),
        plan_id: "chat-request".to_owned(),
        revision: 1,
        nodes,
    })
}

/// A step given to an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    /// Plan step.
    pub node: String,
    /// Sub-agent that runs it.
    pub agent: String,
    /// Whether the step needs a bound owner approval before it runs (any risk above low).
    pub needs_approval: bool,
}

/// Why a plan cannot be handed out.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AssignError {
    /// No approved agent may use this tool.
    #[error("step {0}: no approved agent may use {1}")]
    NoAgent(String, String),
}

/// Picks, for every step, the approved agent that can run it with the fewest tools (least privilege; ties by id).
/// Only agents supervised by the orchestrator are candidates.
pub fn assign(p: &Plan, approved: &[AgentManifest]) -> Result<Vec<Assignment>, AssignError> {
    p.nodes
        .iter()
        .map(|n| {
            let best = approved
                .iter()
                .filter(|a| a.supervisor == ORCHESTRATOR && a.tools.contains(&n.tool))
                .min_by(|a, b| {
                    a.tools
                        .len()
                        .cmp(&b.tools.len())
                        .then_with(|| a.id.cmp(&b.id))
                })
                .ok_or_else(|| AssignError::NoAgent(n.id.clone(), n.tool.clone()))?;
            Ok(Assignment {
                node: n.id.clone(),
                agent: best.id.clone(),
                needs_approval: tool::manifest(&n.tool).is_none_or(|m| m.risk > Risk::Low),
            })
        })
        .collect()
}

/// The next batch to run: every ready step (dependencies met), at most `MAX_CHILDREN` at a time, in plan order.
#[must_use]
pub fn next_wave(
    p: &Plan,
    assignments: &[Assignment],
    done: &BTreeMap<String, Outcome>,
) -> Vec<Assignment> {
    let ready = plan::ready(p, done);
    let limit = usize::try_from(MAX_CHILDREN).unwrap_or(usize::MAX);
    assignments
        .iter()
        .filter(|a| ready.contains(&a.node))
        .take(limit)
        .cloned()
        .collect()
}

/// Deadline a sub-agent run may use: its manifest's own limit, never more than the time left on the parent.
#[must_use]
pub fn run_deadline(m: &AgentManifest, parent_left: Duration) -> Duration {
    Duration::from_secs(m.limits.seconds).min(parent_left)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::plan::Node;

    fn node(id: &str, tool: &str, deps: &[&str]) -> Node {
        let args = match tool {
            "fs.write" => vec![
                ("path".to_owned(), "a.txt".to_owned()),
                ("content".to_owned(), "x".to_owned()),
                ("expected".to_owned(), "absent".to_owned()),
            ],
            "fs.search" => vec![
                ("path".to_owned(), "a".to_owned()),
                ("query".to_owned(), "q".to_owned()),
            ],
            _ => vec![("path".to_owned(), "a".to_owned())],
        };
        Node {
            id: id.to_owned(),
            tool: tool.to_owned(),
            args,
            depends_on: deps.iter().map(|d| (*d).to_owned()).collect(),
            precondition: String::new(),
            expected_effect: String::new(),
            estimated_bytes: 0,
            verification: String::new(),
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
    fn plain_requests_become_read_only_plans() {
        let p = delegation("Che ore sono?").unwrap();
        assert_eq!(p.nodes.len(), 1);
        assert_eq!(p.nodes[0].tool, "time.now");
        let p = delegation("Dammi una panoramica del workspace").unwrap();
        assert_eq!(
            p.nodes.iter().map(|n| n.tool.as_str()).collect::<Vec<_>>(),
            ["fs.tree", "fs.list"]
        );
        let p = delegation("Cerca nei file fattura marzo.").unwrap();
        assert_eq!(p.nodes[0].tool, "fs.search");
        assert_eq!(p.nodes[0].args[1].1, "fattura marzo");
        let p = delegation("what time is it? search the files for budget").unwrap();
        assert_eq!(p.nodes.len(), 2);
        for n in &p.nodes {
            assert!(
                tool::manifest(&n.tool).is_some_and(|m| m.risk == Risk::Low),
                "{}",
                n.tool
            );
        }
        assert!(plan::validate(&p).is_ok());
        assert!(delegation("raccontami una barzelletta").is_none());
        assert!(delegation("cancella tutti i file").is_none());
    }

    #[test]
    fn every_builtin_manifest_is_valid_and_reaches_only_catalogued_tools() {
        let cat: Vec<&str> = tool::MANIFESTS.iter().map(|m| m.name).collect();
        for a in builtin_agents() {
            a.validate(&cat)
                .unwrap_or_else(|e| panic!("{}: {e:?}", a.id));
        }
    }

    #[test]
    fn only_the_orchestrator_is_supervised_by_the_owner_and_only_the_named_writers_may_write() {
        let all = builtin_agents();
        for a in &all {
            let owner = a.supervisor == "owner";
            assert_eq!(owner, a.id == ORCHESTRATOR, "{}", a.id);
            let writes = a
                .tools
                .iter()
                .any(|t| tool::manifest(t).is_some_and(|m| m.risk > Risk::Low));
            // Writers are a closed list; each write still waits for the
            // owner's approval of its exact fields in the Core's gate.
            let writer = ["scribe", "gardener", "devops", "secretary"].contains(&a.id.as_str());
            assert_eq!(writes, writer, "{}", a.id);
        }
    }

    #[test]
    fn each_step_goes_to_the_narrowest_agent_and_writes_keep_their_approval() {
        let p = plan(vec![
            node("find", "fs.search", &[]),
            node("look", "fs.read", &["find"]),
            node("save", "fs.write", &["look"]),
        ]);
        let a = assign(&p, &builtin_agents()).unwrap();
        let by: BTreeMap<_, _> = a
            .iter()
            .map(|x| (x.node.as_str(), (x.agent.as_str(), x.needs_approval)))
            .collect();
        assert_eq!(by["find"], ("scout", false));
        assert_eq!(by["look"], ("reader", false));
        assert_eq!(by["save"], ("scribe", true));
        // Deterministic: same plan, same assignment.
        assert_eq!(a, assign(&p, &builtin_agents()).unwrap());
    }

    #[test]
    fn a_step_nobody_approved_is_refused_not_given_to_someone_broader() {
        let p = plan(vec![node("save", "fs.write", &[])]);
        let only_readers: Vec<_> = builtin_agents()
            .into_iter()
            .filter(|a| a.id != "scribe")
            .collect();
        assert_eq!(
            assign(&p, &only_readers),
            Err(AssignError::NoAgent("save".into(), "fs.write".into()))
        );
        // Agents outside the orchestrator's supervision are never candidates.
        let mut rogue = builtin_agents().remove(2);
        rogue.supervisor = "owner".into();
        assert!(assign(&plan(vec![node("l", "fs.read", &[])]), &[rogue]).is_err());
    }

    #[test]
    fn waves_follow_dependencies_and_never_exceed_the_fan_out_limit() {
        let mut nodes: Vec<Node> = (0..6)
            .map(|i| node(&format!("s{i}"), "fs.stat", &[]))
            .collect();
        nodes.push(node(
            "end",
            "fs.read",
            &["s0", "s1", "s2", "s3", "s4", "s5"],
        ));
        let p = plan(nodes);
        let a = assign(&p, &builtin_agents()).unwrap();
        let mut done = BTreeMap::new();
        let first = next_wave(&p, &a, &done);
        assert_eq!(first.len(), usize::try_from(MAX_CHILDREN).unwrap());
        assert!(first.iter().all(|x| x.node != "end"));
        for x in &first {
            done.insert(x.node.clone(), Outcome::Succeeded);
        }
        let second = next_wave(&p, &a, &done);
        assert_eq!(
            second.iter().map(|x| x.node.as_str()).collect::<Vec<_>>(),
            ["s4", "s5"]
        );
        for x in &second {
            done.insert(x.node.clone(), Outcome::Succeeded);
        }
        assert_eq!(next_wave(&p, &a, &done)[0].node, "end");
    }

    #[test]
    fn a_sub_agent_never_outlives_its_parent() {
        let m = &builtin_agents()[1];
        assert_eq!(
            run_deadline(m, Duration::from_secs(30)),
            Duration::from_secs(30)
        );
        assert_eq!(
            run_deadline(m, Duration::from_secs(10_000)),
            Duration::from_secs(m.limits.seconds)
        );
    }
}
