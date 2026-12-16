//! M09 against a real PostgreSQL: goals, autonomy levels, triggers with dedup, the dispatch gate and
//! the owner's kill switch (REQ-GOAL-001..004, REQ-AUT-001..004).
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)]

use jarvis_domain::autonomy::{
    Act, AutonomyPolicy, GoalDraft, GoalState, Hold, Level, Schedule, Trigger,
};
use jarvis_domain::{Effect, Scope};
use jarvis_store::{FireOutcome, PrincipalKind, Store, StoreError};
use jarvis_testkit::Cluster;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const DAY: i64 = 86_400;

fn at(unix: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(unix).unwrap()
}

/// 2026-12-15 12:00:00 UTC, a Tuesday noon: outside any quiet window used below.
fn t0() -> OffsetDateTime {
    OffsetDateTime::parse(
        "2026-12-15T12:00:00Z",
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap()
}

fn code(e: &StoreError) -> &'static str {
    match e {
        StoreError::Rejected(d) => d.code,
        other => panic!("expected a rejection, got {other:?}"),
    }
}

fn draft(budget: u32) -> GoalDraft {
    GoalDraft {
        description: "keep the notes folder tidy".into(),
        criteria: vec![
            ("index".into(), "an index file exists".into()),
            ("dupes".into(), "no duplicate notes".into()),
        ],
        scope: Scope::new(["fs.read", "fs.write"], "notes"),
        budget_runs: budget,
    }
}

async fn setup() -> (Cluster, Store) {
    let cl = Cluster::start();
    let s = Store::connect(&cl.config(), 16).unwrap();
    s.migrate().await.unwrap();
    s.register_principal("owner", PrincipalKind::OwnerDevice, t0())
        .await
        .unwrap();
    s.register_principal("agent-p", PrincipalKind::Agent, t0())
        .await
        .unwrap();
    s.add_rule("owner", "goal.activate", Effect::Allow, t0())
        .await
        .unwrap();
    (cl, s)
}

async fn active_goal(s: &Store, budget: u32) -> Uuid {
    let g = s
        .create_goal("owner", &draft(budget), 3, None, None, t0())
        .await
        .unwrap();
    s.transition_goal(g, GoalState::Approved, "owner", "", t0())
        .await
        .unwrap();
    s.transition_goal(g, GoalState::Active, "owner", "", t0())
        .await
        .unwrap();
    g
}

fn event_trigger(source: &str) -> Trigger {
    Trigger {
        source: source.into(),
        predicate: String::new(),
        tz_offset_min: 0,
        schedule: Schedule::Event,
        cooldown_secs: 0,
        expires_at: t0().unix_timestamp() + 30 * DAY,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_goal_needs_criteria_and_scope_and_follows_its_state_machine_with_history() {
    let (_cl, s) = setup().await;
    let mut bad = draft(3);
    bad.criteria.clear();
    assert_eq!(
        code(
            &s.create_goal("owner", &bad, 3, None, None, t0())
                .await
                .unwrap_err()
        ),
        "goal.incomplete"
    );
    let mut bad = draft(3);
    bad.scope = Scope::new(Vec::<String>::new(), "notes");
    assert_eq!(
        code(
            &s.create_goal("owner", &bad, 3, None, None, t0())
                .await
                .unwrap_err()
        ),
        "goal.incomplete"
    );

    let g = s
        .create_goal("owner", &draft(3), 2, None, None, t0())
        .await
        .unwrap();
    // Skipping approval is refused; an agent cannot approve its own goal.
    assert_eq!(
        code(
            &s.transition_goal(g, GoalState::Active, "owner", "", t0())
                .await
                .unwrap_err()
        ),
        "goal.bad_transition"
    );
    assert_eq!(
        code(
            &s.transition_goal(g, GoalState::Approved, "agent-p", "", t0())
                .await
                .unwrap_err()
        ),
        "owner.only"
    );
    s.transition_goal(g, GoalState::Approved, "owner", "", t0())
        .await
        .unwrap();
    // Activation re-evaluates policy: without the allow rule it is refused, with it, it works.
    assert_eq!(
        code(
            &s.transition_goal(g, GoalState::Active, "agent-p", "", t0())
                .await
                .unwrap_err()
        ),
        "goal.policy"
    );
    s.transition_goal(g, GoalState::Active, "owner", "", t0())
        .await
        .unwrap();
    s.transition_goal(g, GoalState::Paused, "owner", "going away", t0())
        .await
        .unwrap();
    // Resuming re-evaluates policy again: revoke the rule and the resume is refused.
    s.add_rule("owner", "goal.activate", Effect::Deny, t0())
        .await
        .unwrap();
    assert_eq!(
        code(
            &s.transition_goal(g, GoalState::Active, "owner", "", t0())
                .await
                .unwrap_err()
        ),
        "goal.policy"
    );
    assert_eq!(
        s.goal_row(g).await.unwrap().unwrap().state,
        GoalState::Paused
    );
    // Invalid moves leave state alone; cancelling is final and the whole history stays.
    assert_eq!(
        code(
            &s.transition_goal(g, GoalState::Completed, "owner", "", t0())
                .await
                .unwrap_err()
        ),
        "goal.bad_transition"
    );
    s.transition_goal(g, GoalState::Cancelled, "owner", "no longer needed", t0())
        .await
        .unwrap();
    assert_eq!(
        code(
            &s.transition_goal(g, GoalState::Active, "owner", "", t0())
                .await
                .unwrap_err()
        ),
        "goal.bad_transition"
    );
    let h: Vec<String> = s
        .goal_history(g)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.1)
        .collect();
    assert_eq!(h, ["DRAFT", "APPROVED", "ACTIVE", "PAUSED", "CANCELLED"]);
    assert!(s.verify_audit(None).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn progress_counts_verified_evidence_only_and_a_failed_step_never_counts() {
    let (_cl, s) = setup().await;
    let g = active_goal(&s, 3).await;
    assert_eq!(s.goal_progress(g).await.unwrap(), (0, 2));
    assert_eq!(
        code(
            &s.add_goal_evidence(g, "nope", true, true, "", t0())
                .await
                .unwrap_err()
        ),
        "goal.no_criterion"
    );
    s.add_goal_evidence(g, "index", true, false, "agent says so", t0())
        .await
        .unwrap();
    assert_eq!(
        s.goal_progress(g).await.unwrap(),
        (0, 2),
        "unverified claims do not count"
    );
    s.add_goal_evidence(g, "index", true, true, "index.md found", t0())
        .await
        .unwrap();
    assert_eq!(s.goal_progress(g).await.unwrap(), (1, 2));
    s.add_goal_evidence(
        g,
        "index",
        false,
        true,
        "index.md vanished; password=hunter2hunter2",
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(
        s.goal_progress(g).await.unwrap(),
        (0, 2),
        "a later failure replaces the success"
    );
    assert_eq!(
        code(
            &s.transition_goal(g, GoalState::Completed, "owner", "", t0())
                .await
                .unwrap_err()
        ),
        "goal.unverified"
    );
    s.add_goal_evidence(g, "index", true, true, "", t0())
        .await
        .unwrap();
    s.add_goal_evidence(g, "dupes", true, true, "", t0())
        .await
        .unwrap();
    assert_eq!(s.goal_progress(g).await.unwrap(), (2, 2));
    s.transition_goal(g, GoalState::Completed, "owner", "verified", t0())
        .await
        .unwrap();
    s.set_goal_blocked(g, "waiting for owner review", t0())
        .await
        .unwrap();
    assert_eq!(
        s.goal_row(g).await.unwrap().unwrap().blocked_by,
        "waiting for owner review"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn expiry_and_scope_changes_need_owner_review_and_an_agent_cannot_raise_its_budget() {
    let (_cl, s) = setup().await;
    let g = s
        .create_goal(
            "owner",
            &draft(3),
            3,
            None,
            Some(t0() + Duration::days(1)),
            t0(),
        )
        .await
        .unwrap();
    s.transition_goal(g, GoalState::Approved, "owner", "", t0())
        .await
        .unwrap();
    s.transition_goal(g, GoalState::Active, "owner", "", t0())
        .await
        .unwrap();
    assert_eq!(s.expire_goals(t0()).await.unwrap(), 0);
    assert_eq!(s.expire_goals(t0() + Duration::days(2)).await.unwrap(), 1);
    let row = s.goal_row(g).await.unwrap().unwrap();
    assert_eq!((row.state, row.needs_review), (GoalState::Paused, true));
    assert_eq!(
        code(
            &s.transition_goal(g, GoalState::Active, "owner", "", t0())
                .await
                .unwrap_err()
        ),
        "goal.needs_review"
    );
    assert_eq!(
        code(&s.review_goal(g, "agent-p", t0()).await.unwrap_err()),
        "owner.only"
    );
    s.review_goal(g, "owner", t0()).await.unwrap();
    s.transition_goal(g, GoalState::Active, "owner", "", t0())
        .await
        .unwrap();

    // A changed scope pauses the goal until the owner looks again; the agent cannot change it.
    assert_eq!(
        code(
            &s.change_goal_scope(g, &Scope::new(["fs.write"], ""), "agent-p", t0())
                .await
                .unwrap_err()
        ),
        "owner.only"
    );
    s.change_goal_scope(
        g,
        &Scope::new(["fs.read", "fs.write", "fs.list"], "notes"),
        "owner",
        t0(),
    )
    .await
    .unwrap();
    let row = s.goal_row(g).await.unwrap().unwrap();
    assert_eq!((row.state, row.needs_review), (GoalState::Paused, true));
    // Budgets: only the owner raises them, and never below what was already spent.
    assert_eq!(
        code(
            &s.raise_goal_budget(g, 100, "agent-p", t0())
                .await
                .unwrap_err()
        ),
        "owner.only"
    );
    s.raise_goal_budget(g, 9, "owner", t0()).await.unwrap();
    assert_eq!(s.goal_row(g).await.unwrap().unwrap().budget_runs, 9);
}

#[tokio::test(flavor = "multi_thread")]
async fn autonomy_levels_are_per_capability_owner_set_and_destructive_effects_always_ask() {
    let (_cl, s) = setup().await;
    s.add_rule("agent-p", "tool.fs.write", Effect::Allow, t0())
        .await
        .unwrap();
    // Nothing granted means L0: observe only.
    assert_eq!(
        s.autonomy_level("agent-p", "fs.write").await.unwrap(),
        Level::L0
    );
    assert_eq!(
        s.decide_effect("agent-p", "fs.write", "tool.fs.write", false, true, false)
            .await
            .unwrap(),
        Act::Observe
    );
    assert_eq!(
        code(
            &s.set_autonomy_level("agent-p", "fs.write", Level::L5, "agent-p", t0())
                .await
                .unwrap_err()
        ),
        "owner.only"
    );
    assert_eq!(
        s.autonomy_level("agent-p", "fs.write").await.unwrap(),
        Level::L0,
        "an agent cannot grant itself autonomy"
    );
    s.set_autonomy_level("agent-p", "fs.write", Level::L3, "owner", t0())
        .await
        .unwrap();
    s.set_autonomy_level("agent-p", "fs.read", Level::L1, "owner", t0())
        .await
        .unwrap();
    assert_eq!(
        s.decide_effect("agent-p", "fs.write", "tool.fs.write", false, true, false)
            .await
            .unwrap(),
        Act::Execute
    );
    assert_eq!(
        s.decide_effect("agent-p", "fs.write", "tool.fs.write", false, false, false)
            .await
            .unwrap(),
        Act::NeedApproval
    );
    assert_eq!(
        s.decide_effect("agent-p", "fs.read", "tool.fs.write", false, true, false)
            .await
            .unwrap(),
        Act::Suggest,
        "levels are per capability"
    );
    s.set_autonomy_level("agent-p", "fs.write", Level::L5, "owner", t0())
        .await
        .unwrap();
    assert_eq!(
        s.decide_effect("agent-p", "fs.write", "tool.fs.write", true, true, false)
            .await
            .unwrap(),
        Act::NeedApproval,
        "L5 destructive still asks"
    );
    assert_eq!(
        s.decide_effect("agent-p", "fs.write", "tool.fs.write", true, true, true)
            .await
            .unwrap(),
        Act::Execute
    );
    // Policy beats any level.
    assert_eq!(
        s.decide_effect("agent-p", "fs.write", "tool.fs.delete", false, true, true)
            .await
            .unwrap(),
        Act::Deny
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_duplicate_event_or_a_restarted_clock_never_starts_a_second_run() {
    let (cl, s) = setup().await;
    let g = active_goal(&s, 50).await;
    let roomy = AutonomyPolicy {
        quiet_start: 0,
        quiet_end: 0,
        tz_offset_min: 0,
        max_runs_per_day: 50,
        max_concurrent: 50,
        max_run_secs: 600,
    };
    s.set_autonomy_policy(&roomy, "owner", t0()).await.unwrap();
    let ev = s
        .create_trigger(g, &event_trigger("file.changed"), "owner", t0())
        .await
        .unwrap();
    assert_eq!(
        code(
            &s.create_trigger(g, &event_trigger("x"), "agent-p", t0())
                .await
                .unwrap_err()
        ),
        "owner.only"
    );
    let first = s
        .fire_event("file.changed", &[("path", "notes/a.md")], "evt-1", t0())
        .await
        .unwrap();
    assert!(matches!(first[..], [(id, FireOutcome::Started(_))] if id == ev));
    let again = s
        .fire_event(
            "file.changed",
            &[("path", "notes/a.md")],
            "evt-1",
            t0() + Duration::seconds(5),
        )
        .await
        .unwrap();
    assert_eq!(again, [(ev, FireOutcome::Duplicate)]);
    assert!(matches!(
        s.fire_event("file.changed", &[], "evt-2", t0())
            .await
            .unwrap()[0]
            .1,
        FireOutcome::Started(_)
    ));
    assert!(
        s.fire_event("mail.received", &[], "evt-3", t0())
            .await
            .unwrap()
            .is_empty(),
        "other sources do not match"
    );

    // Scheduled: the same slot, polled twice and again from a fresh connection after a "restart".
    let daily = Trigger {
        source: "schedule".into(),
        schedule: Schedule::Daily {
            minute_of_day: 11 * 60,
        },
        ..event_trigger("schedule")
    };
    // A schedule starts from its creation: made after today's 11:00 slot it must not fire that slot retroactively.
    let late = s.create_trigger(g, &daily, "owner", t0()).await.unwrap();
    assert!(
        s.poll_triggers(t0())
            .await
            .unwrap()
            .iter()
            .all(|p| p.0 != late),
        "a slot before the trigger existed never fires"
    );
    s.set_trigger_enabled(late, false, "owner", t0())
        .await
        .unwrap();
    let sch = s
        .create_trigger(g, &daily, "owner", t0() - Duration::days(1))
        .await
        .unwrap();
    let polled = s.poll_triggers(t0()).await.unwrap();
    let mine: Vec<_> = polled.iter().filter(|p| p.0 == sch).collect();
    assert!(matches!(mine[0].1, FireOutcome::Started(_)), "{mine:?}");
    drop(s);
    let s2 = Store::connect(&cl.config(), 4).unwrap();
    let again = s2.poll_triggers(t0() + Duration::minutes(7)).await.unwrap();
    assert_eq!(
        again.iter().find(|p| p.0 == sch).unwrap().1,
        FireOutcome::Duplicate,
        "same slot after a restart"
    );
    let next_day = s2.poll_triggers(t0() + Duration::days(1)).await.unwrap();
    assert!(
        matches!(
            next_day.iter().find(|p| p.0 == sch).unwrap().1,
            FireOutcome::Started(_)
        ),
        "the next slot is a new run"
    );
    let (db, conn) = cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let n: i64 = db
        .query_one("select count(*) from core.trigger_fire", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(n, 4);
    assert_eq!(s2.goal_row(g).await.unwrap().unwrap().runs_started, 4);

    // A restart finds those runs still ACTIVE with no executor alive: they are closed as failed, once, and audited.
    let closed = s2.interrupt_orphan_goal_runs(t0()).await.unwrap();
    assert_eq!(closed, 4);
    assert_eq!(
        s2.interrupt_orphan_goal_runs(t0()).await.unwrap(),
        0,
        "nothing is closed twice"
    );
    let active: i64 = db
        .query_one(
            "select count(*) from execution.run where state = 'ACTIVE'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(active, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_gate_pauses_dispatch_for_quiet_hours_budget_concurrency_cooldown_and_goal_budget() {
    let (_cl, s) = setup().await;
    let owner_policy = AutonomyPolicy {
        quiet_start: 22 * 60,
        quiet_end: 7 * 60,
        tz_offset_min: 0,
        max_runs_per_day: 3,
        max_concurrent: 2,
        max_run_secs: 600,
    };
    assert_eq!(
        code(
            &s.set_autonomy_policy(&owner_policy, "agent-p", t0())
                .await
                .unwrap_err()
        ),
        "owner.only"
    );
    s.set_autonomy_policy(&owner_policy, "owner", t0())
        .await
        .unwrap();
    let g = active_goal(&s, 50).await;
    let tr = Trigger {
        cooldown_secs: 3600,
        ..event_trigger("e")
    };
    let id = s.create_trigger(g, &tr, "owner", t0()).await.unwrap();
    let noon = t0().unix_timestamp();
    let fire = |k: &'static str, when: i64| {
        let s = s.clone();
        async move { s.fire_trigger(id, k, at(when)).await.unwrap() }
    };
    // Quiet hours (23:00 UTC) hold it, and the hold is audited.
    assert_eq!(
        fire("q", noon + 11 * 3600).await,
        FireOutcome::Held(Hold::QuietHours)
    );
    assert!(matches!(fire("a", noon).await, FireOutcome::Started(_)));
    assert_eq!(
        fire("b", noon + 60).await,
        FireOutcome::Held(Hold::Cooldown)
    );
    assert!(matches!(
        fire("c", noon + 3700).await,
        FireOutcome::Started(_)
    ));
    // Two live autonomous runs reach the concurrency limit.
    assert_eq!(
        fire("d", noon + 7400).await,
        FireOutcome::Held(Hold::Concurrency)
    );
    let (_, p) = s.autonomy_status().await.unwrap();
    assert_eq!(p, owner_policy);
    // Daily budget: finish the live runs so only the day budget can hold the third and fourth.
    let live: Vec<Uuid> = {
        let (db, conn) = _cl.config().connect(tokio_postgres::NoTls).await.unwrap();
        tokio::spawn(conn);
        db.query("select run_id from core.trigger_fire", &[])
            .await
            .unwrap()
            .iter()
            .map(|r| r.get(0))
            .collect()
    };
    for r in live {
        s.cancel_run(r, at(noon + 8000)).await.unwrap();
    }
    assert!(matches!(
        fire("e", noon + 11_000).await,
        FireOutcome::Started(_)
    ));
    assert_eq!(
        fire("f", noon + 14_700).await,
        FireOutcome::Held(Hold::BudgetExhausted)
    );
    // The goal's own run budget stops it on a fresh day.
    s.raise_goal_budget(g, 3, "owner", t0()).await.unwrap();
    assert_eq!(
        fire("g", noon + DAY + 3700).await,
        FireOutcome::Held(Hold::GoalBudget)
    );
    // Overlong runs are reaped.
    assert_eq!(s.reap_overlong_runs(at(noon + 20_000)).await.unwrap(), 1);
    assert_eq!(s.reap_overlong_runs(at(noon + 20_000)).await.unwrap(), 0);
    assert!(s.verify_audit(None).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_owner_suspends_autonomy_without_a_model_and_cancels_live_autonomous_runs() {
    let (_cl, s) = setup().await;
    let g = active_goal(&s, 50).await;
    let id = s
        .create_trigger(g, &event_trigger("e"), "owner", t0())
        .await
        .unwrap();
    let FireOutcome::Started(run) = s.fire_trigger(id, "k1", t0()).await.unwrap() else {
        panic!("expected a run")
    };
    // One task has a leased attempt with an effect in flight, one is only leased, one is queued.
    let busy = s.add_task(run, "busy", 3, t0()).await.unwrap();
    let idle = s
        .add_task(run, "idle", 3, t0() + Duration::seconds(1))
        .await
        .unwrap();
    let queued = s
        .add_task(run, "queued", 3, t0() + Duration::seconds(2))
        .await
        .unwrap();
    let ttl = Duration::seconds(30);
    let a = s.claim_task("w1", ttl, t0()).await.unwrap().unwrap();
    assert_eq!(a.task_id, busy);
    s.begin_effect(a.attempt_id, a.fencing_token, "call-1", t0())
        .await
        .unwrap();
    let b = s.claim_task("w2", ttl, t0()).await.unwrap().unwrap();
    assert_eq!(b.task_id, idle);
    let _ = queued;
    assert_eq!(
        code(&s.suspend_autonomy("agent-p", t0()).await.unwrap_err()),
        "owner.only"
    );
    assert!(!s.autonomy_status().await.unwrap().0);
    let (cancelled, unknown) = s
        .suspend_autonomy("owner", t0() + Duration::seconds(1))
        .await
        .unwrap();
    assert_eq!(
        (cancelled, unknown),
        (1, 1),
        "the in-flight effect is recorded as unknown, not as success or failure"
    );
    // The leases are revoked: the workers' fencing tokens are now stale and nothing more can be claimed.
    assert_eq!(
        code(
            &s.begin_effect(b.attempt_id, b.fencing_token, "x", t0())
                .await
                .unwrap_err()
        ),
        "lease.stale"
    );
    assert_eq!(
        code(
            &s.heartbeat(a.attempt_id, a.fencing_token, ttl, t0())
                .await
                .unwrap_err()
        ),
        "lease.stale"
    );
    assert!(
        s.claim_task("w3", ttl, t0() + Duration::seconds(1))
            .await
            .unwrap()
            .is_none()
    );
    assert!(s.autonomy_status().await.unwrap().0);
    // While suspended nothing starts, whatever the trigger or the event.
    assert_eq!(
        s.fire_trigger(id, "k2", t0() + Duration::seconds(2))
            .await
            .unwrap(),
        FireOutcome::Held(Hold::Suspended)
    );
    assert_eq!(
        code(&s.resume_autonomy("agent-p", t0()).await.unwrap_err()),
        "owner.only"
    );
    s.resume_autonomy("owner", t0() + Duration::seconds(3))
        .await
        .unwrap();
    assert!(matches!(
        s.fire_trigger(id, "k3", t0() + Duration::seconds(4))
            .await
            .unwrap(),
        FireOutcome::Started(_)
    ));
    assert!(s.verify_audit(None).await.is_ok());
}
