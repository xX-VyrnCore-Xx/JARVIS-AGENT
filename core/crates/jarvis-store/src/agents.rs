//! Agent registry, run tree, shared budget, governance and lineage (REQ-CAT-*, REQ-AGT-*, REQ-GOV-*).
//!
//! Every state change is one transaction: the row, its event and its audit record commit together.

#![allow(clippy::too_many_arguments)]

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::DomainError;
use jarvis_domain::Scope;
use jarvis_domain::agent::{self, AgentManifest, Limits, Registry, RunState, Verdict, child_terms};
use jarvis_domain::tool;
use time::{Duration, OffsetDateTime};
use tokio_postgres::Transaction;
use uuid::Uuid;

use crate::audit::{AuditEvent, append};
use crate::{Store, StoreError};

fn reject(class: ErrorClass, code: &'static str, message: &'static str) -> StoreError {
    StoreError::Rejected(DomainError {
        class,
        code,
        message,
        retryable: false,
    })
}

/// One run in a delegation tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineageRow {
    /// Run.
    pub run_id: Uuid,
    /// Parent, none for the root.
    pub parent: Option<Uuid>,
    /// Agent.
    pub agent_id: String,
    /// Agent version.
    pub version: i32,
    /// State.
    pub state: String,
    /// Depth from the root.
    pub depth: i32,
}

/// One recorded step of a run, already redacted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRow {
    /// Action digest.
    pub action: String,
    /// Outcome.
    pub ok: bool,
    /// Whether the agent was entitled to ask.
    pub authorized: bool,
    /// Model that produced it, when one did.
    pub model_id: Option<String>,
    /// Policy decision text.
    pub decision: String,
    /// Redacted detail.
    pub detail: String,
}

struct Live {
    root: Uuid,
    agent: String,
    version: i32,
    state: RunState,
    depth: i32,
    scope: Scope,
    deadline: OffsetDateTime,
}

fn body(m: &AgentManifest) -> String {
    format!(
        "id={};version={};purpose={};tools={};scopes={};model={};tokens={};tools_max={};nim={};seconds={};supervisor={}",
        m.id,
        m.version,
        m.purpose,
        m.tools.join(","),
        m.data_scopes.join(","),
        m.model,
        m.limits.tokens,
        m.limits.tool_calls,
        m.limits.nim_attempts,
        m.limits.seconds,
        m.supervisor
    )
}

async fn lock_run(tx: &Transaction<'_>, run: Uuid) -> Result<Live, StoreError> {
    let r = tx
        .query_opt(
            "select root_run_id, agent_id, agent_version, state, depth, scope_actions, scope_prefix, deadline_at
             from core.agent_run where run_id = $1 for update",
            &[&run],
        )
        .await?
        .ok_or_else(|| reject(ErrorClass::InvalidArgument, "agent.run_unknown", "no such agent run"))?;
    Ok(Live {
        root: r.get(0),
        agent: r.get(1),
        version: r.get(2),
        state: RunState::parse(&r.get::<_, String>(3))
            .ok_or(StoreError::Corrupt("agent run state"))?,
        depth: r.get(4),
        scope: Scope::new(r.get::<_, Vec<String>>(5), r.get::<_, String>(6)),
        deadline: r.get(7),
    })
}

async fn move_run(
    tx: &Transaction<'_>,
    run: Uuid,
    from: RunState,
    to: RunState,
    actor: &str,
    detail: &str,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    tx.execute(
        "update core.agent_run set state = $2, revision = revision + 1, updated_at = $3 where run_id = $1",
        &[&run, &to.as_str(), &now],
    )
    .await?;
    let (clean, _) = tool::redact(detail);
    tx.execute(
        "insert into core.agent_event (run_id, from_state, to_state, actor, detail, at) values ($1, $2, $3, $4, $5, $6)",
        &[&run, &from.as_str(), &to.as_str(), &actor, &clean, &now],
    )
    .await?;
    append(
        tx,
        &AuditEvent {
            actor,
            action: &format!("agent.run.{}", to.as_str().to_lowercase()),
            subject: &run.to_string(),
            outcome: "ok",
        },
        now,
    )
    .await?;
    Ok(())
}

async fn manifest_state(
    tx: &Transaction<'_>,
    agent: &str,
    version: i32,
) -> Result<Option<Registry>, StoreError> {
    Ok(tx
        .query_opt(
            "select state from core.agent_manifest where agent_id = $1 and version = $2",
            &[&agent, &version],
        )
        .await?
        .and_then(|r| Registry::parse(&r.get::<_, String>(0))))
}

async fn cancel_tree(
    tx: &Transaction<'_>,
    root: Uuid,
    actor: &str,
    detail: &str,
    now: OffsetDateTime,
) -> Result<u64, StoreError> {
    let rows = tx
        .query(
            "select run_id, state from core.agent_run where root_run_id = $1 and state not in ('SUCCEEDED','FAILED','CANCELLED') for update",
            &[&root],
        )
        .await?;
    let mut n = 0;
    for r in &rows {
        let from = RunState::parse(&r.get::<_, String>(1))
            .ok_or(StoreError::Corrupt("agent run state"))?;
        move_run(tx, r.get(0), from, RunState::Cancelled, actor, detail, now).await?;
        n += 1;
    }
    Ok(n)
}

/// A manifest as the registry holds it, for the owner to review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRow {
    /// Agent id.
    pub agent_id: String,
    /// Version.
    pub version: i32,
    /// Digest the owner approves.
    pub digest: String,
    /// PROPOSED, APPROVED, REJECTED or REVOKED.
    pub state: String,
    /// Purpose.
    pub purpose: String,
    /// Tools.
    pub tools: Vec<String>,
    /// Data scopes.
    pub scopes: Vec<String>,
    /// Model constraint.
    pub model: String,
    /// Supervisor.
    pub supervisor: String,
    /// Tool call limit.
    pub tool_calls: u64,
    /// Lifetime limit, seconds.
    pub seconds: u64,
}

fn field<'a>(body: &'a str, key: &str) -> &'a str {
    body.split(';')
        .find_map(|kv| kv.strip_prefix(key).and_then(|r| r.strip_prefix('=')))
        .unwrap_or("")
}

fn list_of(v: &str) -> Vec<String> {
    v.split(',')
        .filter(|x| !x.is_empty())
        .map(str::to_owned)
        .collect()
}

impl Store {
    /// Every manifest on record, newest proposals last within an agent.
    pub async fn list_agents(&self) -> Result<Vec<AgentRow>, StoreError> {
        let c = self.pool().get().await?;
        let rows = c
            .query(
                "select agent_id, version, digest, state, body from core.agent_manifest order by agent_id, version",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let b: String = r.get(4);
                AgentRow {
                    agent_id: r.get(0),
                    version: r.get(1),
                    digest: r.get(2),
                    state: r.get(3),
                    purpose: field(&b, "purpose").to_owned(),
                    tools: list_of(field(&b, "tools")),
                    scopes: list_of(field(&b, "scopes")),
                    model: field(&b, "model").to_owned(),
                    supervisor: field(&b, "supervisor").to_owned(),
                    tool_calls: field(&b, "tools_max").parse().unwrap_or(0),
                    seconds: field(&b, "seconds").parse().unwrap_or(0),
                }
            })
            .collect())
    }

    /// Records a manifest proposal. Nothing runs until the owner approves this exact digest.
    pub async fn propose_agent(
        &self,
        m: &AgentManifest,
        catalogue: &[&str],
        proposer: &str,
        now: OffsetDateTime,
    ) -> Result<String, StoreError> {
        m.validate(catalogue).map_err(|_| {
            reject(
                ErrorClass::InvalidArgument,
                "agent.manifest_invalid",
                "the manifest is incomplete, unknown or above the hard limits",
            )
        })?;
        let digest = m.digest();
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let v = i32::try_from(m.version).unwrap_or(i32::MAX);
        let n = tx
            .execute(
                "insert into core.agent_manifest (agent_id, version, digest, body, state, proposed_by, proposed_at)
                 values ($1, $2, $3, $4, 'PROPOSED', $5, $6) on conflict do nothing",
                &[&m.id, &v, &digest, &body(m), &proposer, &now],
            )
            .await?;
        if n == 0 {
            return Err(reject(
                ErrorClass::Conflict,
                "agent.version_exists",
                "this agent version already exists; propose a new version",
            ));
        }
        append(
            &tx,
            &AuditEvent {
                actor: proposer,
                action: "agent.proposed",
                subject: &m.id,
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(digest)
    }

    /// The owner approves or rejects a proposal, naming the digest they reviewed. Only an owner device
    /// may decide: an agent or service principal can never approve anything (REQ-GOV-003).
    pub async fn decide_agent(
        &self,
        agent: &str,
        version: u32,
        reviewed_digest: &str,
        approve: bool,
        decider: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let kind: Option<String> = tx
            .query_opt("select kind from security.principal where principal_id = $1 and revoked_at is null", &[&decider])
            .await?
            .map(|r| r.get(0));
        if kind.as_deref() != Some("owner_device") {
            append(
                &tx,
                &AuditEvent {
                    actor: decider,
                    action: "agent.decision",
                    subject: agent,
                    outcome: "denied_not_owner",
                },
                now,
            )
            .await?;
            tx.commit().await?;
            return Err(reject(
                ErrorClass::PermissionDenied,
                "agent.owner_only",
                "only the owner can review agent manifests",
            ));
        }
        let v = i32::try_from(version).unwrap_or(i32::MAX);
        let to = if approve { "APPROVED" } else { "REJECTED" };
        let n = tx
            .execute(
                "update core.agent_manifest set state = $3, decided_by = $4, decided_at = $5
                 where agent_id = $1 and version = $2 and state = 'PROPOSED' and digest = $6",
                &[&agent, &v, &to, &decider, &now, &reviewed_digest],
            )
            .await?;
        if n == 0 {
            return Err(reject(
                ErrorClass::Conflict,
                "agent.not_pending",
                "no pending proposal with that digest",
            ));
        }
        append(
            &tx,
            &AuditEvent {
                actor: decider,
                action: "agent.decision",
                subject: agent,
                outcome: to,
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Withdraws an approved version and cancels every live run of it, in every tree.
    pub async fn revoke_agent(
        &self,
        agent: &str,
        version: u32,
        decider: &str,
        now: OffsetDateTime,
    ) -> Result<u64, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let owner = tx
            .query_opt("select 1 from security.principal where principal_id = $1 and kind = 'owner_device' and revoked_at is null", &[&decider])
            .await?
            .is_some();
        if !owner {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "agent.owner_only",
                "only the owner can revoke an agent",
            ));
        }
        let v = i32::try_from(version).unwrap_or(i32::MAX);
        let n = tx
            .execute(
                "update core.agent_manifest set state = 'REVOKED', decided_by = $3, decided_at = $4
                 where agent_id = $1 and version = $2 and state = 'APPROVED'",
                &[&agent, &v, &decider, &now],
            )
            .await?;
        if n == 0 {
            return Err(reject(
                ErrorClass::Conflict,
                "agent.not_active",
                "the version is not active",
            ));
        }
        let mut cancelled = 0;
        let rows = tx
            .query(
                "select run_id, state from core.agent_run where agent_id = $1 and agent_version = $2
                 and state not in ('SUCCEEDED','FAILED','CANCELLED') for update",
                &[&agent, &v],
            )
            .await?;
        for r in &rows {
            let from = RunState::parse(&r.get::<_, String>(1))
                .ok_or(StoreError::Corrupt("agent run state"))?;
            move_run(
                &tx,
                r.get(0),
                from,
                RunState::Cancelled,
                decider,
                "agent revoked",
                now,
            )
            .await?;
            cancelled += 1;
        }
        append(
            &tx,
            &AuditEvent {
                actor: decider,
                action: "agent.revoked",
                subject: agent,
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(cancelled)
    }

    /// Registry state of a version.
    pub async fn agent_registry_state(
        &self,
        agent: &str,
        version: u32,
    ) -> Result<Option<Registry>, StoreError> {
        let c = self.pool().get().await?;
        let v = i32::try_from(version).unwrap_or(i32::MAX);
        Ok(c.query_opt(
            "select state from core.agent_manifest where agent_id = $1 and version = $2",
            &[&agent, &v],
        )
        .await?
        .and_then(|r| Registry::parse(&r.get::<_, String>(0))))
    }

    /// Starts a root run of an APPROVED agent with a bounded scope, budget and lifetime.
    pub async fn start_agent_run(
        &self,
        agent: &str,
        version: u32,
        principal: &str,
        scope: &Scope,
        budget: Limits,
        ttl: Duration,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let v = i32::try_from(version).unwrap_or(i32::MAX);
        if manifest_state(&tx, agent, v).await? != Some(Registry::Approved) {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "agent.inactive",
                "the agent is not approved: it stays inactive",
            ));
        }
        let row = tx
            .query_one(
                "select body from core.agent_manifest where agent_id = $1 and version = $2",
                &[&agent, &v],
            )
            .await?;
        let body: String = row.get(0);
        let tools = body
            .split(";tools=")
            .nth(1)
            .and_then(|r| r.split(';').next())
            .unwrap_or("");
        let allowed: Vec<&str> = tools.split(',').filter(|t| !t.is_empty()).collect();
        if scope
            .actions()
            .iter()
            .any(|a| !allowed.contains(&a.as_str()))
        {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "agent.scope_exceeds_manifest",
                "the scope asks for a tool the manifest does not declare",
            ));
        }
        let run = Uuid::new_v4();
        let actions: Vec<&str> = scope.actions().iter().map(String::as_str).collect();
        tx.execute(
            "insert into core.agent_run (run_id, root_run_id, parent_run_id, agent_id, agent_version, principal_id, depth, state, scope_actions, scope_prefix, deadline_at, created_at, updated_at)
             values ($1, $1, null, $2, $3, $4, 0, 'CREATED', $5, $6, $7, $8, $8)",
            &[&run, &agent, &v, &principal, &actions, &scope.prefix(), &(now + ttl), &now],
        )
        .await?;
        let (t, k, n) = (
            budget.tokens as i64,
            budget.tool_calls as i64,
            budget.nim_attempts as i64,
        );
        tx.execute(
            "insert into core.agent_budget (root_run_id, tokens_limit, tools_limit, nim_limit) values ($1, $2, $3, $4)",
            &[&run, &t, &k, &n],
        )
        .await?;
        tx.execute(
            "insert into core.agent_event (run_id, from_state, to_state, actor, at) values ($1, null, 'CREATED', $2, $3)",
            &[&run, &principal, &now],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: principal,
                action: "agent.run.created",
                subject: &run.to_string(),
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(run)
    }

    /// Creates a child run: the intersection of the parent's and the request's permissions, the earlier
    /// deadline, depth + 1, at most four live children (REQ-AGT-002, REQ-AGT-004).
    pub async fn spawn_child(
        &self,
        parent: Uuid,
        agent: &str,
        version: u32,
        requested: &Scope,
        deadline: Option<Duration>,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let p = lock_run(&tx, parent).await?;
        if p.state.terminal() {
            return Err(reject(
                ErrorClass::Conflict,
                "agent.parent_finished",
                "the parent run has finished",
            ));
        }
        let v = i32::try_from(version).unwrap_or(i32::MAX);
        if manifest_state(&tx, agent, v).await? != Some(Registry::Approved) {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "agent.inactive",
                "the agent is not approved: it stays inactive",
            ));
        }
        let live: i64 = tx
            .query_one(
                "select count(*) from core.agent_run where parent_run_id = $1 and state not in ('SUCCEEDED','FAILED','CANCELLED')",
                &[&parent],
            )
            .await?
            .get(0);
        let left =
            std::time::Duration::try_from(p.deadline - now).unwrap_or(std::time::Duration::ZERO);
        let req_deadline = deadline.and_then(|d| std::time::Duration::try_from(d).ok());
        let (scope, dl) = child_terms(
            u32::try_from(p.depth).unwrap_or(u32::MAX),
            u32::try_from(live).unwrap_or(u32::MAX),
            &p.scope,
            requested,
            left,
            req_deadline,
        )
        .map_err(|e| match e {
            agent::SpawnDenied::Depth => reject(
                ErrorClass::ResourceExhausted,
                "agent.depth",
                "the delegation is too deep",
            ),
            agent::SpawnDenied::FanOut => reject(
                ErrorClass::ResourceExhausted,
                "agent.fan_out",
                "too many live children",
            ),
            agent::SpawnDenied::NoPermission => reject(
                ErrorClass::PermissionDenied,
                "agent.no_permission",
                "the parent cannot grant any of what was asked",
            ),
            agent::SpawnDenied::DeadlinePassed => reject(
                ErrorClass::DeadlineExceeded,
                "agent.deadline",
                "the parent's deadline has passed",
            ),
        })?;
        let principal: String = tx
            .query_one(
                "select principal_id from core.agent_run where run_id = $1",
                &[&parent],
            )
            .await?
            .get(0);
        let run = Uuid::new_v4();
        let actions: Vec<&str> = scope.actions().iter().map(String::as_str).collect();
        let until = now + Duration::try_from(dl).unwrap_or(Duration::ZERO);
        tx.execute(
            "insert into core.agent_run (run_id, root_run_id, parent_run_id, agent_id, agent_version, principal_id, depth, state, scope_actions, scope_prefix, deadline_at, created_at, updated_at)
             values ($1, $2, $3, $4, $5, $6, $7, 'CREATED', $8, $9, $10, $11, $11)",
            &[&run, &p.root, &parent, &agent, &v, &principal, &(p.depth + 1), &actions, &scope.prefix(), &until, &now],
        )
        .await?;
        tx.execute(
            "insert into core.agent_event (run_id, from_state, to_state, actor, detail, at) values ($1, null, 'CREATED', $2, $3, $4)",
            &[&run, &principal, &format!("child of {parent}"), &now],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: &principal,
                action: "agent.run.created",
                subject: &run.to_string(),
                outcome: "child",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(run)
    }

    /// Moves a run along the lifecycle. Invalid moves, a revoked agent and an expired deadline are refused
    /// (only cancellation is always possible).
    pub async fn transition_agent_run(
        &self,
        run: Uuid,
        to: RunState,
        actor: &str,
        detail: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let r = lock_run(&tx, run).await?;
        if !r.state.can_become(to) {
            return Err(reject(
                ErrorClass::Conflict,
                "agent.bad_transition",
                "that transition is not allowed from the current state",
            ));
        }
        if to != RunState::Cancelled {
            if manifest_state(&tx, &r.agent, r.version).await? != Some(Registry::Approved) {
                return Err(reject(
                    ErrorClass::PermissionDenied,
                    "agent.inactive",
                    "the agent is no longer approved",
                ));
            }
            if r.deadline <= now && to != RunState::Failed {
                return Err(reject(
                    ErrorClass::DeadlineExceeded,
                    "agent.deadline",
                    "the run's deadline has passed",
                ));
            }
        }
        move_run(&tx, run, r.state, to, actor, detail, now).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Reserves resources from the budget shared by the whole tree; refuses anything beyond the limit,
    /// atomically, so parallel children cannot overshoot (REQ-GOV-001).
    pub async fn reserve_agent_budget(
        &self,
        run: Uuid,
        tokens: u64,
        tools: u64,
        nim: u64,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let r = lock_run(&tx, run).await?;
        // `lock_run` locked this row only; the budget update below is the atomic arbiter.
        if r.state.terminal() || r.deadline <= now {
            return Err(reject(
                ErrorClass::Conflict,
                "agent.not_live",
                "the run is finished or past its deadline",
            ));
        }
        let (t, k, n) = (tokens as i64, tools as i64, nim as i64);
        let ok = tx
            .execute(
                "update core.agent_budget set tokens_used = tokens_used + $2, tools_used = tools_used + $3, nim_used = nim_used + $4
                 where root_run_id = $1 and tokens_used + $2 <= tokens_limit and tools_used + $3 <= tools_limit and nim_used + $4 <= nim_limit",
                &[&r.root, &t, &k, &n],
            )
            .await?;
        if ok == 0 {
            append(
                &tx,
                &AuditEvent {
                    actor: "core",
                    action: "agent.budget",
                    subject: &run.to_string(),
                    outcome: "exhausted",
                },
                now,
            )
            .await?;
            tx.commit().await?;
            return Err(reject(
                ErrorClass::ResourceExhausted,
                "agent.budget_exhausted",
                "the shared budget does not allow that",
            ));
        }
        tx.commit().await?;
        Ok(())
    }

    /// `(tokens, tools, nim)` used so far by the tree rooted at `root`.
    pub async fn agent_budget_used(&self, root: Uuid) -> Result<(i64, i64, i64), StoreError> {
        let c = self.pool().get().await?;
        let r = c
            .query_one("select tokens_used, tools_used, nim_used from core.agent_budget where root_run_id = $1", &[&root])
            .await?;
        Ok((r.get(0), r.get(1), r.get(2)))
    }

    /// Records one step and applies the deterministic governance rules: a pause moves the run to WAITING,
    /// a quarantine cancels the whole tree; both are audited (REQ-GOV-002).
    pub async fn record_agent_step(
        &self,
        run: Uuid,
        action_digest: &str,
        ok: bool,
        authorized: bool,
        model_id: Option<&str>,
        decision: &str,
        detail: &str,
        now: OffsetDateTime,
    ) -> Result<Verdict, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let r = lock_run(&tx, run).await?;
        if r.state.terminal() {
            return Err(reject(
                ErrorClass::Conflict,
                "agent.not_live",
                "the run has finished",
            ));
        }
        let (clean, _) = tool::redact(detail);
        tx.execute(
            "insert into core.agent_step (run_id, action, ok, authorized, model_id, decision, detail, at) values ($1,$2,$3,$4,$5,$6,$7,$8)",
            &[&run, &action_digest, &ok, &authorized, &model_id, &decision, &clean, &now],
        )
        .await?;
        let rows = tx
            .query("select action, ok, authorized from core.agent_step where run_id = $1 order by step_id desc limit 250", &[&run])
            .await?;
        let mut steps: Vec<agent::Step> = rows
            .iter()
            .map(|x| agent::Step {
                action: x.get(0),
                ok: x.get(1),
                authorized: x.get(2),
            })
            .collect();
        steps.reverse();
        let verdict = agent::govern(&steps);
        match &verdict {
            Verdict::Continue => {}
            Verdict::Pause(why) => {
                if r.state.can_become(RunState::Waiting) {
                    move_run(&tx, run, r.state, RunState::Waiting, "governance", why, now).await?;
                }
                append(
                    &tx,
                    &AuditEvent {
                        actor: "governance",
                        action: "agent.paused",
                        subject: &run.to_string(),
                        outcome: why,
                    },
                    now,
                )
                .await?;
            }
            Verdict::Quarantine(why) => {
                cancel_tree(&tx, r.root, "governance", why, now).await?;
                append(
                    &tx,
                    &AuditEvent {
                        actor: "governance",
                        action: "agent.quarantined",
                        subject: &run.to_string(),
                        outcome: why,
                    },
                    now,
                )
                .await?;
            }
        }
        tx.commit().await?;
        Ok(verdict)
    }

    /// A typed result of `run`, readable by its parent through the orchestrator.
    pub async fn submit_agent_result(
        &self,
        run: Uuid,
        kind: &str,
        reference: &str,
        payload: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let r = lock_run(&tx, run).await?;
        if r.state.terminal() {
            return Err(reject(
                ErrorClass::Conflict,
                "agent.not_live",
                "the run has finished",
            ));
        }
        let (clean, _) = tool::redact(payload);
        let n = tx
            .execute(
                "insert into core.agent_result (run_id, kind, reference, payload, at)
                 select $1, $2, $3, $4, $5 where $2 in ('text','file_ref','summary') and length($4) <= 4096",
                &[&run, &kind, &reference, &clean, &now],
            )
            .await?;
        if n == 0 {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "agent.result_invalid",
                "unknown result kind or payload too large",
            ));
        }
        tx.commit().await?;
        Ok(())
    }

    /// Results of the direct children of `parent`, oldest first.
    pub async fn child_results(
        &self,
        parent: Uuid,
    ) -> Result<Vec<(Uuid, String, String, String)>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query(
            "select r.run_id, r.kind, r.reference, r.payload from core.agent_result r
             join core.agent_run a on a.run_id = r.run_id where a.parent_run_id = $1 order by r.result_id",
            &[&parent],
        )
        .await?
        .iter()
        .map(|x| (x.get(0), x.get(1), x.get(2), x.get(3)))
        .collect())
    }

    /// Compare-and-set claim on a shared resource: succeeds only against the revision the caller read,
    /// so two agents can never silently overwrite the same revision (REQ-AGT-003). Returns the new revision.
    pub async fn claim_agent_resource(
        &self,
        run: Uuid,
        resource: &str,
        expected_revision: i64,
        now: OffsetDateTime,
    ) -> Result<i64, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let r = lock_run(&tx, run).await?;
        if r.state.terminal() || r.deadline <= now {
            return Err(reject(
                ErrorClass::Conflict,
                "agent.not_live",
                "the run is finished or past its deadline",
            ));
        }
        let rev = if expected_revision == 0 {
            tx.query_opt(
                "insert into core.agent_resource (resource, revision, holder) values ($1, 1, $2) on conflict do nothing returning revision",
                &[&resource, &run],
            )
            .await?
            .map(|x| x.get::<_, i64>(0))
        } else {
            tx.query_opt(
                "update core.agent_resource set revision = revision + 1, holder = $3 where resource = $1 and revision = $2 returning revision",
                &[&resource, &expected_revision, &run],
            )
            .await?
            .map(|x| x.get::<_, i64>(0))
        };
        let Some(rev) = rev else {
            return Err(reject(
                ErrorClass::Conflict,
                "agent.resource_conflict",
                "the resource changed since it was read",
            ));
        };
        tx.commit().await?;
        Ok(rev)
    }

    /// Every run of the tree rooted at `root`, parents before children.
    pub async fn agent_lineage(&self, root: Uuid) -> Result<Vec<LineageRow>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query(
            "select run_id, parent_run_id, agent_id, agent_version, state, depth from core.agent_run where root_run_id = $1 order by depth, created_at, run_id",
            &[&root],
        )
        .await?
        .iter()
        .map(|x| LineageRow { run_id: x.get(0), parent: x.get(1), agent_id: x.get(2), version: x.get(3), state: x.get(4), depth: x.get(5) })
        .collect())
    }

    /// The recorded steps of one run (redacted at write time).
    pub async fn agent_steps(&self, run: Uuid) -> Result<Vec<StepRow>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query("select action, ok, authorized, model_id, decision, detail from core.agent_step where run_id = $1 order by step_id", &[&run])
            .await?
            .iter()
            .map(|x| StepRow { action: x.get(0), ok: x.get(1), authorized: x.get(2), model_id: x.get(3), decision: x.get(4), detail: x.get(5) })
            .collect())
    }

    /// The state history of one run.
    pub async fn agent_events(
        &self,
        run: Uuid,
    ) -> Result<Vec<(Option<String>, String, String)>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query("select from_state, to_state, actor from core.agent_event where run_id = $1 order by event_id", &[&run])
            .await?
            .iter()
            .map(|x| (x.get(0), x.get(1), x.get(2)))
            .collect())
    }

    /// State of a run.
    pub async fn agent_run_state(&self, run: Uuid) -> Result<Option<RunState>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select state from core.agent_run where run_id = $1",
            &[&run],
        )
        .await?
        .and_then(|r| RunState::parse(&r.get::<_, String>(0))))
    }

    /// After a restart: durable runs stay as they are, except that a run of an agent that is no longer
    /// approved, or past its deadline, is cancelled instead of resumed. Returns `(kept, cancelled)`.
    pub async fn recover_agent_runs(&self, now: OffsetDateTime) -> Result<(u64, u64), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let rows = tx
            .query(
                "select r.run_id, r.state, (m.state = 'APPROVED' and r.deadline_at > $1) as keep
                 from core.agent_run r join core.agent_manifest m on m.agent_id = r.agent_id and m.version = r.agent_version
                 where r.state not in ('SUCCEEDED','FAILED','CANCELLED') order by r.run_id for update of r",
                &[&now],
            )
            .await?;
        let (mut kept, mut cancelled) = (0, 0);
        for r in &rows {
            if r.get::<_, bool>(2) {
                kept += 1;
            } else {
                let from = RunState::parse(&r.get::<_, String>(1))
                    .ok_or(StoreError::Corrupt("agent run state"))?;
                move_run(
                    &tx,
                    r.get(0),
                    from,
                    RunState::Cancelled,
                    "core",
                    "not resumed after restart: agent revoked or deadline passed",
                    now,
                )
                .await?;
                cancelled += 1;
            }
        }
        tx.commit().await?;
        Ok((kept, cancelled))
    }
}
