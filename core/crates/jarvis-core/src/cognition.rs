//! The only door from model output to execution (REQ-COG-001, REQ-COG-003).
//!
//! A model proposes; this gate disposes. The proposal is untrusted data: it is accepted only from a
//! COMPLETE stream, must name a registered tool, must pass default-deny policy for the acting
//! principal, and for destructive tools additionally needs clarity (no guessing a target) and an
//! exact-parameter one-time approval. The only effect of an accepted proposal is a queued task; this
//! module has no way to run anything itself.

use jarvis_domain::intent::{Execution, Intent, decide_execution};
use jarvis_store::{ApprovalToken, Store, StoreError};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::inference::{Outcome, StructError, parse_structured};

/// A tool the Core knows about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSpec {
    /// Name; the policy action is `tool.<name>`.
    pub name: &'static str,
    /// Destroys or overwrites data.
    pub destructive: bool,
}

/// Result of submitting a model proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Disposition {
    /// Queued as a task; nothing has executed yet.
    Queued {
        /// Run.
        run_id: Uuid,
        /// Task.
        task_id: Uuid,
    },
    /// Refused, with a stable reason.
    Refused(&'static str),
    /// The user must confirm the target before anything can happen.
    NeedsClarification,
    /// An exact-parameter approval is required first.
    NeedsApproval,
}

/// The gate.
pub struct ToolGate {
    store: Store,
    tools: Vec<ToolSpec>,
}

impl ToolGate {
    /// Creates a gate over the registered `tools`.
    #[must_use]
    pub fn new(store: Store, tools: Vec<ToolSpec>) -> Self {
        Self { store, tools }
    }

    /// Submits a model proposal on behalf of `principal` (the authenticated actor, never a name the
    /// model wrote). `intent` is the deterministic classification of the user's own request.
    pub async fn submit(
        &self,
        principal: &str,
        proposal: &Outcome,
        intent: &Intent,
        approval: Option<&ApprovalToken>,
        now: OffsetDateTime,
    ) -> Result<Disposition, StoreError> {
        let v = match parse_structured(proposal, &["tool", "args"]) {
            Ok(v) => v,
            Err(StructError::Incomplete) => return Ok(Disposition::Refused("proposal.incomplete")),
            Err(_) => return Ok(Disposition::Refused("proposal.malformed")),
        };
        let Some(name) = v["tool"].as_str() else {
            return Ok(Disposition::Refused("proposal.malformed"));
        };
        let Some(spec) = self.tools.iter().find(|t| t.name == name) else {
            return Ok(Disposition::Refused("tool.unknown"));
        };
        let action = format!("tool.{name}");
        if !self.store.authorize(principal, &action).await?.is_allowed() {
            return Ok(Disposition::Refused("policy.denied"));
        }
        let args = v["args"].to_string();
        if spec.destructive {
            // Even if the model called a destructive tool for a harmless-looking request, the
            // user's own request decides: it must have been a clear, destructive one.
            match decide_execution(&Intent {
                destructive: true,
                ..intent.clone()
            }) {
                Execution::NeedsClarification => return Ok(Disposition::NeedsClarification),
                _ => {
                    let Some(token) = approval else {
                        return Ok(Disposition::NeedsApproval);
                    };
                    if self
                        .store
                        .consume_approval(token, principal, &action, name, args.as_bytes(), now)
                        .await
                        .is_err()
                    {
                        return Ok(Disposition::Refused("approval.invalid"));
                    }
                }
            }
        }
        let run_id = self.store.create_run(principal, now).await?;
        let task_id = self
            .store
            .add_task_with_params(run_id, name, &args, 3, now)
            .await?;
        Ok(Disposition::Queued { run_id, task_id })
    }
}
