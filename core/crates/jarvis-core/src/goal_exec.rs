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
use time::OffsetDateTime;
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

/// Most files looked at, and most events raised, per scan: a huge or churning folder never stalls the scheduler.
const SCAN_FILES: usize = 5000;
const SCAN_EVENTS: usize = 20;

/// Files under `root` (no dotfiles, no symlinks, depth <= 6) with their modification time in ns and size.
fn scan_workspace(root: &std::path::Path) -> std::collections::HashMap<String, (i128, u64)> {
    let mut out = std::collections::HashMap::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            if out.len() >= SCAN_FILES {
                return out;
            }
            let name = e.file_name();
            let Some(n) = name.to_str() else { continue };
            if n.starts_with('.') {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if depth < 6 {
                    stack.push((e.path(), depth + 1));
                }
            } else if let (Ok(md), Ok(rel)) = (
                e.metadata(),
                e.path()
                    .strip_prefix(root)
                    .map(std::path::Path::to_path_buf),
            ) {
                let mtime = md
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| i128::try_from(d.as_nanos()).unwrap_or(0));
                if let Some(r) = rel.to_str() {
                    out.insert(r.to_owned(), (mtime, md.len()));
                }
            }
        }
    }
    out
}

impl Daemon {
    /// File-change events for triggers: the first scan only records a baseline (nothing that already exists is "new"); later
    /// scans raise `file.changed` for files created or modified since, deduplicated by path, time and size. Runs started by
    /// an event go through the same gate and the same step executor as scheduled ones.
    pub(crate) async fn workspace_events(self: &Arc<Self>, now: OffsetDateTime) {
        let Some(root) = self.workspace.get().cloned() else {
            return;
        };
        if !self.store.has_event_triggers(now).await.unwrap_or(false) {
            // Forget the baseline so a trigger created later does not fire for what changed before it existed.
            *self
                .ws_snapshot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            return;
        }
        let Ok(current) = tokio::task::spawn_blocking(move || scan_workspace(&root)).await else {
            return;
        };
        let changed: Vec<(String, (i128, u64))> = {
            let mut g = self
                .ws_snapshot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let list = g
                .as_ref()
                .map(|old| {
                    current
                        .iter()
                        .filter(|(k, v)| old.get(*k) != Some(*v))
                        .map(|(k, v)| (k.clone(), *v))
                        .collect()
                })
                .unwrap_or_default();
            *g = Some(current);
            list
        };
        for (path, (mtime, len)) in changed.into_iter().take(SCAN_EVENTS) {
            let dir = path.rsplit_once('/').map_or(".", |(d, _)| d).to_owned();
            let id = format!("{path}:{mtime}:{len}");
            match self
                .store
                .fire_event("file.changed", &[("path", &path), ("dir", &dir)], &id, now)
                .await
            {
                Ok(fired) => {
                    for (_, outcome) in fired {
                        if let jarvis_store::FireOutcome::Started(run) = outcome {
                            let d = self.clone();
                            tokio::spawn(async move { d.run_goal_steps(run).await });
                        }
                    }
                }
                Err(e) => tracing::warn!(error = %e, "file event could not be delivered"),
            }
        }
    }
}
