//! Autonomous execution of a goal's steps (REQ-GOAL-*, REQ-AUT-*). When a schedule starts a run, the Core performs the goal's
//! steps itself, with no client present, under the same policy as any tool call plus the owner's autonomy levels:
//!
//! * only read-only, low-risk tools, only those named in the goal's scope (anything else is HELD, never run);
//! * every step re-checks policy and the per-capability level (L3 or higher) at the moment it runs;
//! * the run stops at the first step that fails or is held, when the kill switch cancels it, or at the owner's time limit;
//! * a step tied to a criterion records what the Core itself observed as verified evidence, success or failure.

use std::sync::Arc;
use std::time::Duration;

use jarvis_domain::autonomy::Act;
use jarvis_domain::tool::{self, Risk, SideEffect};
use uuid::Uuid;

use crate::Daemon;

/// Why a step was not run.
fn held(detail: impl Into<String>) -> (&'static str, String) {
    ("HELD", detail.into())
}

impl Daemon {
    /// Runs the steps of the goal behind `run` and ends the run. Never panics; every outcome is recorded.
    pub(crate) async fn run_goal_steps(self: &Arc<Self>, run: Uuid) {
        let limit = self
            .store
            .autonomy_status()
            .await
            .map_or(600, |(_, p)| p.max_run_secs.max(10));
        let ok = tokio::time::timeout(
            Duration::from_secs(u64::try_from(limit).unwrap_or(600)),
            self.goal_steps_inner(run),
        )
        .await
        .unwrap_or(false);
        // A run that carries a worker task ends when that task completes; only step-only runs are closed here.
        if self.store.run_has_task(run).await.unwrap_or(true) {
            return;
        }
        if let Err(e) = self.store.finish_goal_run(run, ok, self.clock.now()).await {
            tracing::warn!(error = %e, "could not close an autonomous run");
        }
    }

    async fn goal_steps_inner(self: &Arc<Self>, run: Uuid) -> bool {
        let Ok(Some((goal, owner))) = self.store.goal_of_run(run).await else {
            return false;
        };
        let (Ok(steps), Ok(scope)) = (
            self.store.goal_steps(goal).await,
            self.store.goal_scope(goal).await,
        ) else {
            return false;
        };
        for s in steps {
            // The kill switch (or the reaper) may have ended the run while an earlier step was working.
            if self.store.run_state(run).await.ok().flatten().as_deref() != Some("ACTIVE") {
                return false;
            }
            let (state, detail) = self.one_step(&owner, &scope, &s.tool, &s.args).await;
            let now = self.clock.now();
            if let Err(e) = self
                .store
                .record_step_result(run, s.ord, &s.tool, state, &detail, now)
                .await
            {
                tracing::warn!(error = %e, "could not record a step result");
            }
            if let (Some(key), true) = (&s.criterion, state != "HELD") {
                let note = format!("automatic: {} {}", s.tool, state.to_lowercase());
                let _ = self
                    .store
                    .add_goal_evidence(goal, key, state == "SUCCEEDED", true, &note, now)
                    .await;
            }
            if state != "SUCCEEDED" {
                return false;
            }
        }
        true
    }

    async fn one_step(
        &self,
        owner: &str,
        scope: &[String],
        name: &str,
        args: &[(String, String)],
    ) -> (&'static str, String) {
        let action = format!("tool.{name}");
        let Some(m) = tool::manifest(name) else {
            return ("FAILED", "unknown tool".to_owned());
        };
        if m.side_effect != SideEffect::None || m.risk != Risk::Low {
            return held("autonomous runs are read-only; this step would change something");
        }
        if !scope.contains(&action) {
            return held("outside the goal's scope");
        }
        match self
            .store
            .decide_effect(owner, &action, &action, false, true, false)
            .await
        {
            Ok(Act::Execute) => {}
            Ok(Act::Deny) => return held("policy does not allow it"),
            Ok(_) => {
                return held(format!(
                    "the autonomy level for {action} is below L3; the owner must raise it"
                ));
            }
            Err(_) => return ("FAILED", "policy unavailable".to_owned()),
        }
        let proposal = match self.propose_tool(owner, m, args.to_vec()).await {
            Ok(p) => p,
            Err(e) => return ("FAILED", e.message().to_owned()),
        };
        let Some(run_id) = Uuid::parse_str(&proposal.run_id).ok() else {
            return ("FAILED", "run not recorded".to_owned());
        };
        let Some(row) = self.store.get_tool_run(run_id).await.ok().flatten() else {
            return ("FAILED", "run not recorded".to_owned());
        };
        self.run_audit("autonomy", run_id, "goal step").await;
        match self.run_tool(owner, run_id, row, m, None).await {
            Ok(out) if out.state == "SUCCEEDED" => ("SUCCEEDED", out.output),
            Ok(out) => ("FAILED", out.detail),
            Err(e) => ("FAILED", e.message().to_owned()),
        }
    }
}
