//! Read models for the owner's Goals, Automations, Devices and Security screens. Plain listings of what the other modules
//! already record; nothing here changes state.

use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Store, StoreError};

/// A goal with its progress, for listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalSummary {
    /// Id.
    pub goal_id: Uuid,
    /// What is wanted.
    pub description: String,
    /// State name.
    pub state: String,
    /// Priority 1..5.
    pub priority: i32,
    /// Runs started.
    pub runs_started: i32,
    /// Run budget.
    pub budget_runs: i32,
    /// Criteria with verified success.
    pub criteria_met: i64,
    /// Criteria in total.
    pub criteria_total: i64,
    /// Waiting for the owner to review.
    pub needs_review: bool,
    /// What it waits on.
    pub blocked_by: String,
    /// Allowed actions.
    pub scope_actions: Vec<String>,
    /// Criteria as `key: text`.
    pub criteria: Vec<String>,
}

/// A trigger with its goal, for listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerSummary {
    /// Id.
    pub trigger_id: Uuid,
    /// Goal it belongs to.
    pub goal_id: Uuid,
    /// Goal description.
    pub goal: String,
    /// `every`, `daily` or `event`.
    pub kind: String,
    /// Seconds (`every`), minute of day (`daily`), 0 (`event`).
    pub arg: i64,
    /// Event source.
    pub source: String,
    /// Enabled.
    pub enabled: bool,
    /// Unix seconds of the last start, 0 if never.
    pub last_fire: i64,
    /// Unix seconds after which it never fires.
    pub expires: i64,
    /// Starts so far.
    pub fires: i64,
}

/// A device bound to a principal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRow {
    /// First 12 hex characters of the certificate fingerprint (enough to tell devices apart; never the whole value).
    pub short: String,
    /// Full fingerprint hex, needed to revoke.
    pub fingerprint: String,
    /// Principal.
    pub principal: String,
    /// Unix seconds paired.
    pub paired_at: i64,
    /// Unix seconds revoked, 0 if active.
    pub revoked_at: i64,
}

/// One audit record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditLine {
    /// Sequence number.
    pub seq: i64,
    /// Unix seconds.
    pub at: i64,
    /// Who.
    pub actor: String,
    /// What.
    pub action: String,
    /// On what.
    pub subject: String,
    /// Result.
    pub outcome: String,
}

fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    b.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

impl Store {
    /// Every goal, newest first.
    pub async fn list_goals(&self) -> Result<Vec<GoalSummary>, StoreError> {
        let c = self.pool().get().await?;
        let rows = c
            .query(
                "select g.goal_id, g.description, g.state, g.priority, g.runs_started, g.budget_runs, g.needs_review, g.blocked_by, g.scope_actions,
                        (select count(*) from core.goal_criterion k where k.goal_id = g.goal_id),
                        (select count(*) from core.goal_criterion k where k.goal_id = g.goal_id and coalesce((select e.ok and e.verified from core.goal_evidence e where e.goal_id = k.goal_id and e.key = k.key order by e.at desc limit 1), false)),
                        array(select k.key || ': ' || k.text from core.goal_criterion k where k.goal_id = g.goal_id order by k.key)
                   from core.goal g order by g.created_at desc limit 200",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| GoalSummary {
                goal_id: r.get(0),
                description: r.get(1),
                state: r.get(2),
                priority: r.get(3),
                runs_started: r.get(4),
                budget_runs: r.get(5),
                needs_review: r.get(6),
                blocked_by: r.get(7),
                scope_actions: r.get(8),
                criteria_total: r.get(9),
                criteria_met: r.get(10),
                criteria: r.get(11),
            })
            .collect())
    }

    /// Every trigger with its goal, newest first.
    pub async fn list_triggers(&self) -> Result<Vec<TriggerSummary>, StoreError> {
        let c = self.pool().get().await?;
        let rows = c
            .query(
                "select t.trigger_id, t.goal_id, g.description, t.schedule_kind, t.schedule_arg, t.source, t.enabled,
                        coalesce(extract(epoch from t.last_fire_at)::bigint, 0), extract(epoch from t.expires_at)::bigint,
                        (select count(*) from core.trigger_fire f where f.trigger_id = t.trigger_id)
                   from core.trigger t join core.goal g using (goal_id) order by t.created_at desc limit 200",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| TriggerSummary {
                trigger_id: r.get(0),
                goal_id: r.get(1),
                goal: r.get(2),
                kind: r.get(3),
                arg: r.get(4),
                source: r.get(5),
                enabled: r.get(6),
                last_fire: r.get(7),
                expires: r.get(8),
                fires: r.get(9),
            })
            .collect())
    }

    /// Devices ever paired, newest first.
    pub async fn list_devices(&self) -> Result<Vec<DeviceRow>, StoreError> {
        let c = self.pool().get().await?;
        let rows = c
            .query(
                "select fingerprint, principal_id, extract(epoch from paired_at)::bigint, coalesce(extract(epoch from revoked_at)::bigint, 0)
                   from security.device order by paired_at desc limit 200",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let f: Vec<u8> = r.get(0);
                let full = hex(&f);
                DeviceRow {
                    short: full.chars().take(12).collect(),
                    fingerprint: full,
                    principal: r.get(1),
                    paired_at: r.get(2),
                    revoked_at: r.get(3),
                }
            })
            .collect())
    }

    /// The newest `limit` audit records (at most 200), newest first.
    pub async fn audit_tail(&self, limit: i64) -> Result<Vec<AuditLine>, StoreError> {
        let c = self.pool().get().await?;
        let rows = c
            .query(
                "select seq, ts_micros / 1000000, actor, action, subject, outcome from security.audit_log order by seq desc limit $1",
                &[&limit.clamp(1, 200)],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| AuditLine {
                seq: r.get(0),
                at: r.get(1),
                actor: r.get(2),
                action: r.get(3),
                subject: r.get(4),
                outcome: r.get(5),
            })
            .collect())
    }

    /// Run starts of automations in the last `hours` hours.
    pub async fn recent_fires(&self, since: OffsetDateTime) -> Result<i64, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_one(
            "select count(*) from core.trigger_fire where fired_at >= $1",
            &[&since],
        )
        .await?
        .get(0))
    }
}

impl Store {
    /// Enables or disables a trigger (owner only). A disabled trigger never fires.
    pub async fn set_trigger_enabled(
        &self,
        trigger: Uuid,
        enabled: bool,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        crate::goals::owner_check(self, by, now).await?;
        let c = self.pool().get().await?;
        let n = c
            .execute(
                "update core.trigger set enabled = $2 where trigger_id = $1",
                &[&trigger, &enabled],
            )
            .await?;
        if n == 0 {
            return Err(StoreError::Corrupt("unknown trigger"));
        }
        Ok(())
    }
}

/// Fails unless `who` is an owner device (the same rule the goal and agent decisions use).
pub async fn owner_only(store: &Store, who: &str, now: OffsetDateTime) -> Result<(), StoreError> {
    crate::goals::owner_check(store, who, now).await
}
