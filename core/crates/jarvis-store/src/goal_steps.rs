//! Steps of a goal and the results of autonomous runs (migration 0029).

use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Store, StoreError};

/// One step of a goal: a typed tool call, optionally tied to the criterion its success evidences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepDef {
    /// Position, from 1.
    pub ord: i16,
    /// Tool name.
    pub tool: String,
    /// Arguments.
    pub args: Vec<(String, String)>,
    /// Criterion key evidenced by this step's success.
    pub criterion: Option<String>,
}

/// What a step did in a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepResultRow {
    /// Run.
    pub run_id: Uuid,
    /// Step position.
    pub ord: i16,
    /// Tool.
    pub tool: String,
    /// `SUCCEEDED`, `FAILED` or `HELD`.
    pub state: String,
    /// Short outcome (redacted, capped).
    pub detail: String,
    /// Unix seconds.
    pub at: i64,
}

impl Store {
    /// Stores the steps of a goal. Only while the goal is a DRAFT and only once; they never change afterwards.
    pub async fn add_goal_steps(&self, goal: Uuid, steps: &[StepDef]) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let draft = tx
            .query_opt(
                "select state from core.goal where goal_id = $1 for update",
                &[&goal],
            )
            .await?
            .is_some_and(|r| r.get::<_, String>(0) == "DRAFT");
        let have: i64 = tx
            .query_one(
                "select count(*) from core.goal_step where goal_id = $1",
                &[&goal],
            )
            .await?
            .get(0);
        if !draft || have > 0 {
            return Err(StoreError::Corrupt(
                "steps can only be set once, on a draft goal",
            ));
        }
        for s in steps {
            let keys: Vec<&str> = s.args.iter().map(|(k, _)| k.as_str()).collect();
            let vals: Vec<&str> = s.args.iter().map(|(_, v)| v.as_str()).collect();
            tx.execute(
                "insert into core.goal_step (goal_id, ord, tool, arg_keys, arg_values, criterion_key) values ($1,$2,$3,$4,$5,$6)",
                &[&goal, &s.ord, &s.tool, &keys, &vals, &s.criterion],
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The steps of a goal, in order.
    pub async fn goal_steps(&self, goal: Uuid) -> Result<Vec<StepDef>, StoreError> {
        let c = self.pool().get().await?;
        let rows = c
            .query(
                "select ord, tool, arg_keys, arg_values, criterion_key from core.goal_step where goal_id = $1 order by ord",
                &[&goal],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let (k, v): (Vec<String>, Vec<String>) = (r.get(2), r.get(3));
                StepDef {
                    ord: r.get(0),
                    tool: r.get(1),
                    args: k.into_iter().zip(v).collect(),
                    criterion: r.get(4),
                }
            })
            .collect())
    }

    /// Ends step-only autonomous runs that were still ACTIVE when this Core started. The lease is exclusive, so no executor of a
    /// previous Core is alive: their steps were interrupted. They are closed as FAILED (never re-run: a step may already have
    /// had its effect observed) and each closure is audited. Runs that carry a worker task are left to that task.
    pub async fn interrupt_orphan_goal_runs(&self, now: OffsetDateTime) -> Result<u64, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let ids: Vec<Uuid> = tx
            .query(
                "update execution.run r set state = 'FAILED', revision = revision + 1, updated_at = $1
                  where r.state = 'ACTIVE'
                    and exists (select 1 from core.trigger_fire f where f.run_id = r.run_id)
                    and not exists (select 1 from execution.task t where t.run_id = r.run_id)
                returning r.run_id",
                &[&now],
            )
            .await?
            .iter()
            .map(|r| r.get(0))
            .collect();
        for id in &ids {
            crate::audit::append(
                &tx,
                &crate::audit::AuditEvent {
                    actor: "core",
                    action: "autonomy.run_interrupted",
                    subject: &id.to_string(),
                    outcome: "failed",
                },
                now,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(ids.len() as u64)
    }

    /// Whether the run carries a worker task (a trigger with a task attached). Such a run is ended by that task's completion,
    /// never by the step executor.
    pub async fn run_has_task(&self, run: Uuid) -> Result<bool, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_one(
            "select exists (select 1 from execution.task where run_id = $1)",
            &[&run],
        )
        .await?
        .get(0))
    }

    /// Actions a goal may use.
    pub async fn goal_scope(&self, goal: Uuid) -> Result<Vec<String>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select scope_actions from core.goal where goal_id = $1",
            &[&goal],
        )
        .await?
        .map(|r| r.get(0))
        .unwrap_or_default())
    }

    /// The goal and owner an autonomous run belongs to.
    pub async fn goal_of_run(&self, run: Uuid) -> Result<Option<(Uuid, String)>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select g.goal_id, g.owner_id from core.trigger_fire f join core.trigger t using (trigger_id) join core.goal g on g.goal_id = t.goal_id where f.run_id = $1",
            &[&run],
        )
        .await?
        .map(|r| (r.get(0), r.get(1))))
    }

    /// Records what one step did (append-only).
    pub async fn record_step_result(
        &self,
        run: Uuid,
        ord: i16,
        tool: &str,
        state: &str,
        detail: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let (clean, _) = jarvis_domain::tool::redact(detail);
        let clean: String = clean.chars().take(1500).collect();
        let c = self.pool().get().await?;
        c.execute(
            "insert into core.goal_step_result (run_id, ord, tool, state, detail, at) values ($1,$2,$3,$4,$5,$6) on conflict do nothing",
            &[&run, &ord, &tool, &state, &clean, &now],
        )
        .await?;
        Ok(())
    }

    /// Ends an autonomous run as SUCCEEDED or FAILED, unless it is no longer ACTIVE (cancelled by the kill switch or the reaper).
    pub async fn finish_goal_run(
        &self,
        run: Uuid,
        ok: bool,
        now: OffsetDateTime,
    ) -> Result<bool, StoreError> {
        let c = self.pool().get().await?;
        let state = if ok { "SUCCEEDED" } else { "FAILED" };
        Ok(c.execute(
            "update execution.run set state = $2, revision = revision + 1, updated_at = $3 where run_id = $1 and state = 'ACTIVE'",
            &[&run, &state, &now],
        )
        .await?
            == 1)
    }

    /// Results of the newest run of each goal's triggers: the last `limit` step results for one goal, newest first.
    pub async fn goal_results(
        &self,
        goal: Uuid,
        limit: i64,
    ) -> Result<Vec<StepResultRow>, StoreError> {
        let c = self.pool().get().await?;
        let rows = c
            .query(
                "select r.run_id, r.ord, r.tool, r.state, r.detail, extract(epoch from r.at)::bigint
                   from core.goal_step_result r
                   join core.trigger_fire f on f.run_id = r.run_id
                   join core.trigger t on t.trigger_id = f.trigger_id
                  where t.goal_id = $1 order by r.at desc, r.ord limit $2",
                &[&goal, &limit.clamp(1, 100)],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| StepResultRow {
                run_id: r.get(0),
                ord: r.get(1),
                tool: r.get(2),
                state: r.get(3),
                detail: r.get(4),
                at: r.get(5),
            })
            .collect())
    }
}
