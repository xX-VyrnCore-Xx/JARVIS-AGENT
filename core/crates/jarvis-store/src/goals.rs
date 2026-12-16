//! Goals, autonomy levels, triggers and the owner's kill switch (REQ-GOAL-001..004, REQ-AUT-001..004).
//!
//! Everything an autonomous run needs to start is decided here by fixed rules; no model is consulted and
//! nothing polls a model. A duplicate event or a restarted clock maps to the same dedup key, so it can
//! never start a second run.

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::autonomy::{
    Act, AutonomyPolicy, GoalDraft, GoalState, Hold, Level, Schedule, Trigger, Usage, act, gate,
    progress, validate_goal,
};
use jarvis_domain::{DomainError, Scope};
use time::OffsetDateTime;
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

/// A goal as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalRow {
    /// State.
    pub state: GoalState,
    /// Runs started so far.
    pub runs_started: i32,
    /// Runs allowed.
    pub budget_runs: i32,
    /// Waiting for the owner to review (expired, or its scope changed).
    pub needs_review: bool,
    /// Revision.
    pub revision: i64,
    /// What it is waiting on.
    pub blocked_by: String,
}

/// What firing a trigger did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FireOutcome {
    /// A run was created.
    Started(Uuid),
    /// This slot or event already fired.
    Duplicate,
    /// A rule held it back.
    Held(Hold),
    /// Not applicable (goal not active, trigger disabled).
    Skipped(&'static str),
}

async fn require_owner(
    tx: &Transaction<'_>,
    who: &str,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    let ok = tx
        .query_opt("select 1 from security.principal where principal_id = $1 and kind = 'owner_device' and revoked_at is null", &[&who])
        .await?
        .is_some();
    if !ok {
        append(
            tx,
            &AuditEvent {
                actor: who,
                action: "autonomy.owner_only",
                subject: "-",
                outcome: "denied",
            },
            now,
        )
        .await?;
        // The audit record of the refusal must survive: commit it by returning a marker the caller maps.
        return Err(reject(
            ErrorClass::PermissionDenied,
            "owner.only",
            "only the owner can do that",
        ));
    }
    Ok(())
}

pub(crate) async fn owner_check(
    store: &Store,
    who: &str,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    let mut c = store.pool().get().await?;
    let tx = c.transaction().await?;
    let denied = require_owner(&tx, who, now).await.err();
    // Keep the audit row of a refusal; nothing else was written.
    tx.commit().await?;
    denied.map_or(Ok(()), Err)
}

async fn goal_event(
    tx: &Transaction<'_>,
    goal: Uuid,
    from: Option<GoalState>,
    to: GoalState,
    actor: &str,
    detail: &str,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    let (clean, _) = jarvis_domain::tool::redact(detail);
    tx.execute(
        "insert into core.goal_event (goal_id, from_state, to_state, actor, detail, at) values ($1,$2,$3,$4,$5,$6)",
        &[&goal, &from.map(GoalState::as_str), &to.as_str(), &actor, &clean, &now],
    )
    .await?;
    append(
        tx,
        &AuditEvent {
            actor,
            action: &format!("goal.{}", to.as_str().to_lowercase()),
            subject: &goal.to_string(),
            outcome: "ok",
        },
        now,
    )
    .await?;
    Ok(())
}

fn row(r: &tokio_postgres::Row) -> Result<GoalRow, StoreError> {
    Ok(GoalRow {
        state: GoalState::parse(&r.get::<_, String>(0)).ok_or(StoreError::Corrupt("goal state"))?,
        runs_started: r.get(1),
        budget_runs: r.get(2),
        needs_review: r.get(3),
        revision: r.get(4),
        blocked_by: r.get(5),
    })
}

const GOAL_COLS: &str = "state, runs_started, budget_runs, needs_review, revision, blocked_by";

async fn latest_evidence(
    tx: &Transaction<'_>,
    goal: Uuid,
) -> Result<(Vec<String>, Vec<(String, bool, bool)>), StoreError> {
    let keys: Vec<String> = tx
        .query(
            "select key from core.goal_criterion where goal_id = $1 order by key",
            &[&goal],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let latest: Vec<(String, bool, bool)> = tx
        .query(
            "select distinct on (key) key, ok, verified from core.goal_evidence where goal_id = $1 order by key, evidence_id desc",
            &[&goal],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect();
    Ok((keys, latest))
}

impl Store {
    /// Creates a DRAFT goal. Without measurable criteria, a scope and a budget it does not exist.
    pub async fn create_goal(
        &self,
        owner: &str,
        d: &GoalDraft,
        priority: i32,
        parent: Option<Uuid>,
        expires_at: Option<OffsetDateTime>,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        validate_goal(d).map_err(|_| {
            reject(
                ErrorClass::InvalidArgument,
                "goal.incomplete",
                "a goal needs a description, measurable criteria, a scope and a budget",
            )
        })?;
        let id = Uuid::new_v4();
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let actions: Vec<&str> = d.scope.actions().iter().map(String::as_str).collect();
        let budget = i32::try_from(d.budget_runs).unwrap_or(i32::MAX);
        tx.execute(
            "insert into core.goal (goal_id, owner_id, description, priority, scope_actions, scope_prefix, budget_runs, parent_id, state, expires_at, created_at, updated_at)
             values ($1,$2,$3,$4,$5,$6,$7,$8,'DRAFT',$9,$10,$10)",
            &[&id, &owner, &d.description, &priority, &actions, &d.scope.prefix(), &budget, &parent, &expires_at, &now],
        )
        .await?;
        for (k, t) in &d.criteria {
            tx.execute(
                "insert into core.goal_criterion (goal_id, key, text) values ($1,$2,$3)",
                &[&id, k, t],
            )
            .await?;
        }
        goal_event(&tx, id, None, GoalState::Draft, owner, "created", now).await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Moves a goal along its state machine. Approval is the owner's alone; activating or resuming
    /// re-evaluates policy (`goal.activate`), refuses a goal that still needs review, and completion needs
    /// every criterion verified.
    pub async fn transition_goal(
        &self,
        goal: Uuid,
        to: GoalState,
        actor: &str,
        detail: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let r = tx
            .query_opt(
                &format!("select {GOAL_COLS} from core.goal where goal_id = $1 for update"),
                &[&goal],
            )
            .await?
            .ok_or_else(|| reject(ErrorClass::InvalidArgument, "goal.unknown", "no such goal"))?;
        let g = row(&r)?;
        if !g.state.can_become(to) {
            return Err(reject(
                ErrorClass::Conflict,
                "goal.bad_transition",
                "that transition is not allowed from the current state",
            ));
        }
        if to == GoalState::Approved {
            require_owner(&tx, actor, now).await.inspect_err(|_| {})?;
        }
        if to == GoalState::Active {
            if g.needs_review {
                return Err(reject(
                    ErrorClass::PermissionDenied,
                    "goal.needs_review",
                    "the owner must review this goal first",
                ));
            }
            let d = self.authorize(actor, "goal.activate").await?;
            if !d.is_allowed() {
                return Err(reject(
                    ErrorClass::PermissionDenied,
                    "goal.policy",
                    "policy does not allow activating this goal",
                ));
            }
        }
        if to == GoalState::Completed {
            let (keys, latest) = latest_evidence(&tx, goal).await?;
            let (met, total) = progress(&keys, &latest);
            if met != total {
                return Err(reject(
                    ErrorClass::Conflict,
                    "goal.unverified",
                    "not every criterion has verified evidence",
                ));
            }
        }
        tx.execute("update core.goal set state = $2, revision = revision + 1, updated_at = $3 where goal_id = $1", &[&goal, &to.as_str(), &now]).await?;
        goal_event(&tx, goal, Some(g.state), to, actor, detail, now).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Records evidence for a criterion. A failure is evidence too and replaces an earlier success.
    pub async fn add_goal_evidence(
        &self,
        goal: Uuid,
        key: &str,
        ok: bool,
        verified: bool,
        detail: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        let (clean, _) = jarvis_domain::tool::redact(detail);
        let n = c
            .execute("insert into core.goal_evidence (goal_id, key, ok, verified, detail, at) select $1,$2,$3,$4,$5,$6 where exists (select 1 from core.goal_criterion where goal_id = $1 and key = $2)", &[&goal, &key, &ok, &verified, &clean, &now])
            .await?;
        if n == 0 {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "goal.no_criterion",
                "the goal has no such criterion",
            ));
        }
        Ok(())
    }

    /// `(met, total)` from verified evidence only.
    pub async fn goal_progress(&self, goal: Uuid) -> Result<(usize, usize), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let (keys, latest) = latest_evidence(&tx, goal).await?;
        Ok(progress(&keys, &latest))
    }

    /// Records what a goal is blocked on.
    pub async fn set_goal_blocked(
        &self,
        goal: Uuid,
        blocked_by: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        c.execute("update core.goal set blocked_by = $2, revision = revision + 1, updated_at = $3 where goal_id = $1", &[&goal, &blocked_by, &now]).await?;
        Ok(())
    }

    /// A goal's current state.
    pub async fn goal_row(&self, goal: Uuid) -> Result<Option<GoalRow>, StoreError> {
        let c = self.pool().get().await?;
        c.query_opt(
            &format!("select {GOAL_COLS} from core.goal where goal_id = $1"),
            &[&goal],
        )
        .await?
        .map(|r| row(&r))
        .transpose()
    }

    /// The state history of a goal.
    pub async fn goal_history(
        &self,
        goal: Uuid,
    ) -> Result<Vec<(Option<String>, String, String)>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query("select from_state, to_state, actor from core.goal_event where goal_id = $1 order by event_id", &[&goal]).await?.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect())
    }

    /// Only the owner may raise a goal's budget; nothing else can (REQ-GOAL-004).
    pub async fn raise_goal_budget(
        &self,
        goal: Uuid,
        new_budget: u32,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        owner_check(self, by, now).await?;
        let c = self.pool().get().await?;
        let b = i32::try_from(new_budget).unwrap_or(i32::MAX);
        let n = c.execute("update core.goal set budget_runs = $2, revision = revision + 1, updated_at = $3 where goal_id = $1 and $2 >= runs_started and $2 > 0", &[&goal, &b, &now]).await?;
        if n == 0 {
            return Err(reject(
                ErrorClass::Conflict,
                "goal.budget_invalid",
                "unknown goal or a budget below what was already used",
            ));
        }
        Ok(())
    }

    /// Only the owner may widen or change a goal's scope; the goal then waits for review.
    pub async fn change_goal_scope(
        &self,
        goal: Uuid,
        scope: &Scope,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        owner_check(self, by, now).await?;
        let c = self.pool().get().await?;
        let actions: Vec<&str> = scope.actions().iter().map(String::as_str).collect();
        c.execute(
            "update core.goal set scope_actions = $2, scope_prefix = $3, needs_review = true,
                    state = case when state = 'ACTIVE' then 'PAUSED' else state end, revision = revision + 1, updated_at = $4
             where goal_id = $1 and state not in ('COMPLETED','FAILED','CANCELLED')",
            &[&goal, &actions, &scope.prefix(), &now],
        )
        .await?;
        Ok(())
    }

    /// The owner reviewed a goal (expired or changed): it may be resumed.
    pub async fn review_goal(
        &self,
        goal: Uuid,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        owner_check(self, by, now).await?;
        let c = self.pool().get().await?;
        c.execute("update core.goal set needs_review = false, expires_at = null, revision = revision + 1, updated_at = $2 where goal_id = $1", &[&goal, &now]).await?;
        Ok(())
    }

    /// Active goals past their expiry pause and wait for the owner. Returns how many.
    pub async fn expire_goals(&self, now: OffsetDateTime) -> Result<u64, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let ids: Vec<Uuid> = tx
            .query("select goal_id from core.goal where state = 'ACTIVE' and expires_at is not null and expires_at <= $1 for update", &[&now])
            .await?
            .iter()
            .map(|r| r.get(0))
            .collect();
        for g in &ids {
            tx.execute("update core.goal set state = 'PAUSED', needs_review = true, revision = revision + 1, updated_at = $2 where goal_id = $1", &[g, &now]).await?;
            goal_event(
                &tx,
                *g,
                Some(GoalState::Active),
                GoalState::Paused,
                "core",
                "expired: owner review required",
                now,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(ids.len() as u64)
    }

    /// Sets the autonomy level a principal has for a capability (owner only).
    pub async fn set_autonomy_level(
        &self,
        principal: &str,
        capability: &str,
        level: Level,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        owner_check(self, by, now).await?;
        let c = self.pool().get().await?;
        let l = i16::from(level.as_u8());
        c.execute("insert into core.autonomy_level (principal_id, capability, level) values ($1,$2,$3) on conflict (principal_id, capability) do update set level = excluded.level", &[&principal, &capability, &l]).await?;
        Ok(())
    }

    /// The level for a capability; no entry means L0 (observe only).
    pub async fn autonomy_level(
        &self,
        principal: &str,
        capability: &str,
    ) -> Result<Level, StoreError> {
        let c = self.pool().get().await?;
        let l: Option<i16> = c
            .query_opt(
                "select level from core.autonomy_level where principal_id = $1 and capability = $2",
                &[&principal, &capability],
            )
            .await?
            .map(|r| r.get(0));
        Ok(l.and_then(|l| u8::try_from(l).ok())
            .and_then(Level::from_u8)
            .unwrap_or(Level::L0))
    }

    /// What an autonomous actor may do with one effect: policy, then level, then approval.
    pub async fn decide_effect(
        &self,
        principal: &str,
        capability: &str,
        action: &str,
        destructive: bool,
        within_bound: bool,
        approved: bool,
    ) -> Result<Act, StoreError> {
        let allowed = self.authorize(principal, action).await?.is_allowed();
        let level = self.autonomy_level(principal, capability).await?;
        Ok(act(level, allowed, destructive, within_bound, approved))
    }

    /// Sets the owner's limits for autonomous work.
    pub async fn set_autonomy_policy(
        &self,
        p: &AutonomyPolicy,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        owner_check(self, by, now).await?;
        let c = self.pool().get().await?;
        let (a, b, tz, d, k, s) = (
            p.quiet_start as i32,
            p.quiet_end as i32,
            p.tz_offset_min as i32,
            p.max_runs_per_day as i32,
            p.max_concurrent as i32,
            p.max_run_secs as i32,
        );
        c.execute(
            "update core.autonomy_state set quiet_start=$1, quiet_end=$2, tz_offset_min=$3, max_runs_per_day=$4, max_concurrent=$5, max_run_secs=$6",
            &[&a, &b, &tz, &d, &k, &s],
        )
        .await?;
        Ok(())
    }

    /// The goal's unexpired trigger of this source, if one exists.
    pub async fn find_trigger(
        &self,
        goal: Uuid,
        source: &str,
        now: OffsetDateTime,
    ) -> Result<Option<Uuid>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select trigger_id from core.trigger where goal_id = $1 and source = $2 and enabled and expires_at > $3 limit 1",
            &[&goal, &source, &now],
        )
        .await?
        .map(|r| r.get(0)))
    }

    /// Whether any enabled, unexpired event trigger exists (the workspace is only scanned when one does).
    pub async fn has_event_triggers(&self, now: OffsetDateTime) -> Result<bool, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_one(
            "select exists (select 1 from core.trigger where enabled and schedule_kind = 'event' and source = 'file.changed' and expires_at > $1)",
            &[&now],
        )
        .await?
        .get(0))
    }

    /// `(suspended, policy)`.
    pub async fn autonomy_status(&self) -> Result<(bool, AutonomyPolicy), StoreError> {
        let c = self.pool().get().await?;
        let r = c.query_one("select suspended, quiet_start, quiet_end, tz_offset_min, max_runs_per_day, max_concurrent, max_run_secs from core.autonomy_state", &[]).await?;
        let g = |i: usize| i64::from(r.get::<_, i32>(i));
        Ok((
            r.get(0),
            AutonomyPolicy {
                quiet_start: g(1),
                quiet_end: g(2),
                tz_offset_min: g(3),
                max_runs_per_day: u32::try_from(g(4)).unwrap_or(0),
                max_concurrent: u32::try_from(g(5)).unwrap_or(0),
                max_run_secs: g(6),
            },
        ))
    }

    /// Creates a trigger for an approved or active goal (owner only).
    pub async fn create_trigger(
        &self,
        goal: Uuid,
        t: &Trigger,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<Uuid, StoreError> {
        owner_check(self, by, now).await?;
        let (kind, arg) = match t.schedule {
            Schedule::Every { secs } => ("every", secs),
            Schedule::Daily { minute_of_day } => ("daily", minute_of_day),
            Schedule::Event => ("event", 0),
        };
        if t.cooldown_secs < 0 || (kind == "every" && arg < 60) {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "trigger.invalid",
                "a schedule may not fire more often than once a minute",
            ));
        }
        let id = Uuid::new_v4();
        let c = self.pool().get().await?;
        let expires = OffsetDateTime::from_unix_timestamp(t.expires_at)
            .map_err(|_| reject(ErrorClass::InvalidArgument, "trigger.invalid", "bad expiry"))?;
        let n = c
            .execute(
                "insert into core.trigger (trigger_id, goal_id, source, predicate, tz_offset_min, schedule_kind, schedule_arg, cooldown_secs, expires_at, created_at)
                 select $1,$2,$3,$4,$5,$6,$7,$8,$9,$10 where exists (select 1 from core.goal where goal_id = $2 and state in ('APPROVED','ACTIVE'))",
                &[&id, &goal, &t.source, &t.predicate, &(t.tz_offset_min as i32), &kind, &arg, &(t.cooldown_secs as i32), &expires, &now],
            )
            .await?;
        if n == 0 {
            return Err(reject(
                ErrorClass::Conflict,
                "trigger.goal_not_ready",
                "the goal must be approved first",
            ));
        }
        Ok(id)
    }

    async fn load_trigger(
        tx: &Transaction<'_>,
        id: Uuid,
    ) -> Result<Option<(Trigger, Uuid, bool, Option<OffsetDateTime>)>, StoreError> {
        let Some(r) = tx
            .query_opt("select source, predicate, tz_offset_min, schedule_kind, schedule_arg, cooldown_secs, expires_at, goal_id, enabled, last_fire_at from core.trigger where trigger_id = $1", &[&id])
            .await?
        else {
            return Ok(None);
        };
        let kind: String = r.get(3);
        let arg: i64 = r.get(4);
        let schedule = match kind.as_str() {
            "every" => Schedule::Every { secs: arg },
            "daily" => Schedule::Daily { minute_of_day: arg },
            _ => Schedule::Event,
        };
        let expires: OffsetDateTime = r.get(6);
        Ok(Some((
            Trigger {
                source: r.get(0),
                predicate: r.get(1),
                tz_offset_min: i64::from(r.get::<_, i32>(2)),
                schedule,
                cooldown_secs: i64::from(r.get::<_, i32>(5)),
                expires_at: expires.unix_timestamp(),
            },
            r.get(7),
            r.get(8),
            r.get(9),
        )))
    }

    /// Fires a trigger for `dedup_key` (a schedule slot or an event id). The run is created in the same
    /// transaction as the dedup record, so a duplicate or a replay after a restart can never start two.
    pub async fn fire_trigger(
        &self,
        trigger: Uuid,
        dedup_key: &str,
        now: OffsetDateTime,
    ) -> Result<FireOutcome, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let key = format!("{trigger}:{dedup_key}");
        let Some((t, goal, enabled, last)) = Self::load_trigger(&tx, trigger).await? else {
            return Ok(FireOutcome::Skipped("unknown_trigger"));
        };
        tx.execute("select 1 from core.autonomy_state for share", &[])
            .await?;
        let (suspended, policy) = {
            let r = tx.query_one("select suspended, quiet_start, quiet_end, tz_offset_min, max_runs_per_day, max_concurrent, max_run_secs from core.autonomy_state", &[]).await?;
            let g = |i: usize| i64::from(r.get::<_, i32>(i));
            (
                r.get::<_, bool>(0),
                AutonomyPolicy {
                    quiet_start: g(1),
                    quiet_end: g(2),
                    tz_offset_min: g(3),
                    max_runs_per_day: u32::try_from(g(4)).unwrap_or(0),
                    max_concurrent: u32::try_from(g(5)).unwrap_or(0),
                    max_run_secs: g(6),
                },
            )
        };
        let g = tx.query_one("select state, owner_id, runs_started, budget_runs from core.goal where goal_id = $1 for update", &[&goal]).await?;
        let (gstate, owner, runs_started, budget): (String, String, i32, i32) =
            (g.get(0), g.get(1), g.get(2), g.get(3));
        if tx
            .query_opt(
                "select 1 from core.trigger_fire where dedup_key = $1",
                &[&key],
            )
            .await?
            .is_some()
        {
            return Ok(FireOutcome::Duplicate);
        }
        if !enabled || gstate != "ACTIVE" {
            return Ok(FireOutcome::Skipped("goal_not_active_or_trigger_disabled"));
        }
        let runs_today: i64 = tx.query_one("select count(*) from core.trigger_fire where fired_at >= date_trunc('day', $1::timestamptz at time zone 'UTC') at time zone 'UTC'", &[&now]).await?.get(0);
        let live: i64 = tx.query_one("select count(*) from core.trigger_fire f join execution.run r on r.run_id = f.run_id where r.state = 'ACTIVE'", &[]).await?.get(0);
        let usage = Usage {
            runs_today: u32::try_from(runs_today).unwrap_or(u32::MAX),
            live: u32::try_from(live).unwrap_or(u32::MAX),
            last_fire: last.map(OffsetDateTime::unix_timestamp),
            goal_runs: u32::try_from(runs_started).unwrap_or(0),
            goal_budget: u32::try_from(budget).unwrap_or(0),
        };
        if let Err(hold) = gate(&t, &policy, &usage, suspended, now.unix_timestamp()) {
            append(
                &tx,
                &AuditEvent {
                    actor: "autonomy",
                    action: "autonomy.held",
                    subject: &trigger.to_string(),
                    outcome: &format!("{hold:?}"),
                },
                now,
            )
            .await?;
            tx.commit().await?;
            return Ok(FireOutcome::Held(hold));
        }
        let run = Uuid::new_v4();
        tx.execute("insert into execution.run (run_id, principal_id, state, created_at, updated_at) values ($1,$2,'ACTIVE',$3,$3)", &[&run, &owner, &now]).await?;
        let n = tx.execute("insert into core.trigger_fire (dedup_key, trigger_id, fired_at, run_id) values ($1,$2,$3,$4) on conflict do nothing", &[&key, &trigger, &now, &run]).await?;
        if n == 0 {
            return Ok(FireOutcome::Duplicate);
        }
        tx.execute(
            "update core.trigger set last_fire_at = $2 where trigger_id = $1",
            &[&trigger, &now],
        )
        .await?;
        if let Some(r) = tx
            .query_opt(
                "select task_kind, task_params from core.trigger where trigger_id = $1 and task_kind is not null",
                &[&trigger],
            )
            .await?
        {
            let (kind, params): (String, String) = (r.get(0), r.get(1));
            tx.execute(
                "insert into execution.task (task_id, run_id, kind, params, state, max_attempts, created_at, updated_at)
                 values ($1,$2,$3,$4,'READY',3,$5,$5)",
                &[&Uuid::new_v4(), &run, &kind, &params, &now],
            )
            .await?;
        }
        tx.execute("update core.goal set runs_started = runs_started + 1, revision = revision + 1, updated_at = $2 where goal_id = $1", &[&goal, &now]).await?;
        append(
            &tx,
            &AuditEvent {
                actor: "autonomy",
                action: "autonomy.run_started",
                subject: &run.to_string(),
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(FireOutcome::Started(run))
    }

    /// Sets the task that runs started by this trigger begin with. Owner only; the kind is validated by the
    /// database and executed only by a worker the owner's policy lets claim it.
    pub async fn set_trigger_task(
        &self,
        trigger: Uuid,
        kind: &str,
        params: &str,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        owner_check(self, by, now).await?;
        let c = self.pool().get().await?;
        let n = c
            .execute(
                "update core.trigger set task_kind = $2, task_params = $3 where trigger_id = $1",
                &[&trigger, &kind, &params],
            )
            .await
            .map_err(|_| {
                reject(
                    ErrorClass::InvalidArgument,
                    "trigger.bad_task",
                    "invalid task kind or parameters",
                )
            })?;
        if n == 0 {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "trigger.unknown",
                "unknown trigger",
            ));
        }
        Ok(())
    }

    /// Fires every schedule trigger whose latest slot is due and not yet fired. Only the latest slot is
    /// considered, so a long downtime does not release a burst of missed runs.
    pub async fn poll_triggers(
        &self,
        now: OffsetDateTime,
    ) -> Result<Vec<(Uuid, FireOutcome)>, StoreError> {
        let ids: Vec<Uuid> = {
            let c = self.pool().get().await?;
            c.query("select trigger_id from core.trigger where enabled and schedule_kind <> 'event' and expires_at > $1 order by trigger_id", &[&now]).await?.iter().map(|r| r.get(0)).collect()
        };
        let mut out = Vec::new();
        for id in ids {
            let t = {
                let mut c = self.pool().get().await?;
                let tx = c.transaction().await?;
                Self::load_trigger(&tx, id).await?
            };
            let Some((t, ..)) = t else { continue };
            let Some(slot) = t.latest_slot(now.unix_timestamp()) else {
                continue;
            };
            // A schedule starts from when it was created: a daily 09:00 trigger made at 10:00 waits for tomorrow.
            let created: OffsetDateTime = {
                let c = self.pool().get().await?;
                c.query_one(
                    "select created_at from core.trigger where trigger_id = $1",
                    &[&id],
                )
                .await?
                .get(0)
            };
            if slot < created.unix_timestamp() {
                continue;
            }
            out.push((
                id,
                self.fire_trigger(id, &format!("slot:{slot}"), now).await?,
            ));
        }
        Ok(out)
    }

    /// Delivers an event to every matching trigger; `event_id` is the dedup key.
    pub async fn fire_event(
        &self,
        source: &str,
        fields: &[(&str, &str)],
        event_id: &str,
        now: OffsetDateTime,
    ) -> Result<Vec<(Uuid, FireOutcome)>, StoreError> {
        let ids: Vec<Uuid> = {
            let c = self.pool().get().await?;
            c.query("select trigger_id from core.trigger where enabled and schedule_kind = 'event' and source = $1 order by trigger_id", &[&source]).await?.iter().map(|r| r.get(0)).collect()
        };
        let mut out = Vec::new();
        for id in ids {
            let t = {
                let mut c = self.pool().get().await?;
                let tx = c.transaction().await?;
                Self::load_trigger(&tx, id).await?
            };
            let Some((t, ..)) = t else { continue };
            if t.matches(source, fields) {
                out.push((
                    id,
                    self.fire_trigger(id, &format!("event:{event_id}"), now)
                        .await?,
                ));
            }
        }
        Ok(out)
    }

    /// The kill switch (REQ-AUT-004): independent of any model, stops new autonomous starts and cancels
    /// every live autonomous run; an effect in flight becomes UNKNOWN and is reconciled by observation.
    /// Returns `(runs cancelled, unknown-effect tasks)`.
    pub async fn suspend_autonomy(
        &self,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(u64, u64), StoreError> {
        owner_check(self, by, now).await?;
        {
            let mut c = self.pool().get().await?;
            let tx = c.transaction().await?;
            tx.execute("update core.autonomy_state set suspended = true, suspended_by = $1, suspended_at = $2", &[&by, &now]).await?;
            append(
                &tx,
                &AuditEvent {
                    actor: by,
                    action: "autonomy.suspended",
                    subject: "-",
                    outcome: "ok",
                },
                now,
            )
            .await?;
            tx.commit().await?;
        }
        let runs: Vec<Uuid> = {
            let c = self.pool().get().await?;
            c.query("select r.run_id from core.trigger_fire f join execution.run r on r.run_id = f.run_id where r.state = 'ACTIVE'", &[]).await?.iter().map(|r| r.get(0)).collect()
        };
        let (mut cancelled, mut unknown) = (0, 0);
        for run in runs {
            let rep = self.cancel_run(run, now).await?;
            cancelled += 1;
            unknown += rep.unknown_effect_tasks;
        }
        Ok((cancelled, unknown))
    }

    /// The owner lifts the suspension.
    pub async fn resume_autonomy(&self, by: &str, now: OffsetDateTime) -> Result<(), StoreError> {
        owner_check(self, by, now).await?;
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute("update core.autonomy_state set suspended = false", &[])
            .await?;
        append(
            &tx,
            &AuditEvent {
                actor: by,
                action: "autonomy.resumed",
                subject: "-",
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Cancels autonomous runs that have lived longer than the owner's maximum. Returns how many.
    pub async fn reap_overlong_runs(&self, now: OffsetDateTime) -> Result<u64, StoreError> {
        let (_, p) = self.autonomy_status().await?;
        let limit = now - time::Duration::seconds(p.max_run_secs);
        let runs: Vec<Uuid> = {
            let c = self.pool().get().await?;
            c.query("select r.run_id from core.trigger_fire f join execution.run r on r.run_id = f.run_id where r.state = 'ACTIVE' and f.fired_at <= $1", &[&limit]).await?.iter().map(|r| r.get(0)).collect()
        };
        let mut n = 0;
        for run in runs {
            self.cancel_run(run, now).await?;
            n += 1;
        }
        Ok(n)
    }
}
