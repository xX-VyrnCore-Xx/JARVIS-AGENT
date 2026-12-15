//! Run/task/effect kernel against a REAL throwaway PostgreSQL (no mocks): fencing, cancellation,
//! unknown-effect handling and reconciliation (REQ-CORE-004, REQ-ARC-005, REQ-RUN-004, REQ-IAM-002).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use jarvis_store::{AttemptOutcome, EffectGate, Observation, PrincipalKind, Store, StoreError};
use jarvis_testkit::Cluster;
use time::{Duration, OffsetDateTime};

fn t0() -> OffsetDateTime {
    OffsetDateTime::parse(
        "2026-12-15T12:00:00Z",
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap()
}

const TTL: Duration = Duration::seconds(30);

async fn setup() -> (Cluster, Store, uuid::Uuid) {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 8).unwrap();
    store.migrate().await.unwrap();
    store
        .register_principal("agent-1", PrincipalKind::OwnerDevice, t0())
        .await
        .unwrap();
    let run = store.create_run("agent-1", t0()).await.unwrap();
    (cl, store, run)
}

fn code(e: &StoreError) -> &'static str {
    match e {
        StoreError::Rejected(d) => d.code,
        other => panic!("expected a rejection, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stale_worker_cannot_commit_after_its_lease_expired_and_the_task_was_reassigned() {
    let (_cl, s, run) = setup().await;
    let task = s.add_task(run, "send", 3, t0()).await.unwrap();
    let a = s.claim_task("w1", TTL, t0()).await.unwrap().unwrap();
    assert!(
        s.claim_task("w2", TTL, t0()).await.unwrap().is_none(),
        "leased task is not dispatchable"
    );
    // Heartbeats extend the lease; after expiry they fail.
    let later = t0() + Duration::seconds(20);
    s.heartbeat(a.attempt_id, a.fencing_token, TTL, later)
        .await
        .unwrap();
    let expired = later + Duration::seconds(31);
    assert_eq!(
        code(
            &s.heartbeat(a.attempt_id, a.fencing_token, TTL, expired)
                .await
                .unwrap_err()
        ),
        "lease.stale"
    );
    // Reconciliation re-queues it (no effect was in flight), a second worker takes over.
    let rep = s.reconcile_leases(expired, false).await.unwrap();
    assert_eq!(
        (rep.expired_attempts, rep.requeued, rep.unknown_effects),
        (1, 1, 0)
    );
    let b = s.claim_task("w2", TTL, expired).await.unwrap().unwrap();
    assert!(b.fencing_token > a.fencing_token);
    // The stale worker is refused on every mutation; the new one succeeds.
    for r in [
        s.complete_attempt(
            a.attempt_id,
            a.fencing_token,
            AttemptOutcome::Succeeded,
            expired,
        )
        .await,
        s.heartbeat(a.attempt_id, a.fencing_token, TTL, expired)
            .await
            .map(|_| String::new()),
        s.begin_effect(a.attempt_id, a.fencing_token, "k", expired)
            .await
            .map(|_| String::new()),
    ] {
        assert_eq!(code(&r.unwrap_err()), "lease.stale");
    }
    // A forged token for the live attempt is refused too.
    assert_eq!(
        code(
            &s.complete_attempt(
                b.attempt_id,
                b.fencing_token + 1,
                AttemptOutcome::Succeeded,
                expired
            )
            .await
            .unwrap_err()
        ),
        "lease.stale"
    );
    assert_eq!(
        s.complete_attempt(
            b.attempt_id,
            b.fencing_token,
            AttemptOutcome::Succeeded,
            expired
        )
        .await
        .unwrap(),
        "SUCCEEDED"
    );
    assert_eq!(s.task_info(task).await.unwrap().unwrap().attempts, 2);
    assert_eq!(s.run_state(run).await.unwrap().unwrap(), "SUCCEEDED");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_after_the_effect_was_sent_is_never_blindly_repeated() {
    let (_cl, s, run) = setup().await;
    let task = s.add_task(run, "send-email", 5, t0()).await.unwrap();
    let a = s.claim_task("w1", TTL, t0()).await.unwrap().unwrap();
    assert_eq!(
        s.begin_effect(a.attempt_id, a.fencing_token, "email-42", t0())
            .await
            .unwrap(),
        EffectGate::Proceed
    );
    // The worker dies after sending but before confirming. Its lease lapses.
    let after = t0() + Duration::seconds(31);
    let rep = s.reconcile_leases(after, false).await.unwrap();
    assert_eq!(
        (rep.unknown_effects, rep.unknown_effect_tasks, rep.requeued),
        (1, 1, 0)
    );
    assert_eq!(
        s.task_info(task).await.unwrap().unwrap().state,
        "UNKNOWN_EFFECT"
    );
    assert_eq!(
        s.unknown_effects().await.unwrap(),
        vec![(task, "email-42".to_owned())]
    );
    // Nothing is dispatched while the outcome is unknown, however many workers ask.
    assert!(s.claim_task("w2", TTL, after).await.unwrap().is_none());
    // Observation says it was NOT sent: the task may run again and the effect may be re-attempted.
    s.resolve_effect(task, "email-42", Observation::Absent, after)
        .await
        .unwrap();
    assert_eq!(s.task_info(task).await.unwrap().unwrap().state, "READY");
    let b = s.claim_task("w2", TTL, after).await.unwrap().unwrap();
    assert_eq!(
        s.begin_effect(b.attempt_id, b.fencing_token, "email-42", after)
            .await
            .unwrap(),
        EffectGate::Proceed
    );
    s.confirm_effect(b.attempt_id, b.fencing_token, "email-42", after)
        .await
        .unwrap();
    assert_eq!(
        s.complete_attempt(
            b.attempt_id,
            b.fencing_token,
            AttemptOutcome::Succeeded,
            after
        )
        .await
        .unwrap(),
        "SUCCEEDED"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_effect_observed_as_done_is_skipped_on_the_next_attempt() {
    let (_cl, s, run) = setup().await;
    let task = s.add_task(run, "pay", 5, t0()).await.unwrap();
    let a = s.claim_task("w1", TTL, t0()).await.unwrap().unwrap();
    s.begin_effect(a.attempt_id, a.fencing_token, "tx-1", t0())
        .await
        .unwrap();
    let after = t0() + Duration::seconds(31);
    s.reconcile_leases(after, false).await.unwrap();
    // While unresolved, even a (hypothetical) attempt cannot start the same effect.
    s.resolve_effect(task, "tx-1", Observation::Confirmed, after)
        .await
        .unwrap();
    let b = s.claim_task("w2", TTL, after).await.unwrap().unwrap();
    assert_eq!(
        s.begin_effect(b.attempt_id, b.fencing_token, "tx-1", after)
            .await
            .unwrap(),
        EffectGate::AlreadyConfirmed
    );
    // Resolving something that is not unknown is refused.
    assert_eq!(
        code(
            &s.resolve_effect(task, "tx-1", Observation::Absent, after)
                .await
                .unwrap_err()
        ),
        "effect.not_unknown"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn success_requires_confirmed_effects_and_failure_with_an_effect_in_flight_is_unknown() {
    let (_cl, s, run) = setup().await;
    let task = s.add_task(run, "t", 3, t0()).await.unwrap();
    let a = s.claim_task("w1", TTL, t0()).await.unwrap().unwrap();
    s.begin_effect(a.attempt_id, a.fencing_token, "e1", t0())
        .await
        .unwrap();
    assert_eq!(
        code(
            &s.complete_attempt(
                a.attempt_id,
                a.fencing_token,
                AttemptOutcome::Succeeded,
                t0()
            )
            .await
            .unwrap_err()
        ),
        "attempt.unconfirmed_effects"
    );
    // A reported failure while the effect is in flight cannot be treated as "nothing happened".
    assert_eq!(
        s.complete_attempt(
            a.attempt_id,
            a.fencing_token,
            AttemptOutcome::TransientFailure,
            t0()
        )
        .await
        .unwrap(),
        "UNKNOWN_EFFECT"
    );
    assert_eq!(
        s.task_info(task).await.unwrap().unwrap().state,
        "UNKNOWN_EFFECT"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn permanent_failure_does_not_retry_and_transient_failure_stops_at_the_cap() {
    let (_cl, s, run) = setup().await;
    let perm = s.add_task(run, "p", 5, t0()).await.unwrap();
    let a = s.claim_task("w", TTL, t0()).await.unwrap().unwrap();
    assert_eq!(a.task_id, perm);
    assert_eq!(
        s.complete_attempt(
            a.attempt_id,
            a.fencing_token,
            AttemptOutcome::PermanentFailure,
            t0()
        )
        .await
        .unwrap(),
        "FAILED"
    );
    assert!(s.claim_task("w", TTL, t0()).await.unwrap().is_none());

    let run2 = s.create_run("agent-1", t0()).await.unwrap();
    let tr = s.add_task(run2, "t", 2, t0()).await.unwrap();
    let a = s.claim_task("w", TTL, t0()).await.unwrap().unwrap();
    assert_eq!(
        s.complete_attempt(
            a.attempt_id,
            a.fencing_token,
            AttemptOutcome::TransientFailure,
            t0()
        )
        .await
        .unwrap(),
        "RETRY_WAIT"
    );
    assert!(
        s.claim_task("w", TTL, t0()).await.unwrap().is_none(),
        "the backoff has not elapsed"
    );
    let a = s
        .claim_task("w", TTL, t0() + time::Duration::minutes(5))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        s.complete_attempt(
            a.attempt_id,
            a.fencing_token,
            AttemptOutcome::TransientFailure,
            t0() + time::Duration::minutes(5)
        )
        .await
        .unwrap(),
        "FAILED"
    );
    assert_eq!(s.task_info(tr).await.unwrap().unwrap().attempts, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn killing_a_run_stops_dispatch_and_records_uncertain_effects() {
    let (_cl, s, run) = setup().await;
    let busy = s.add_task(run, "busy", 3, t0()).await.unwrap();
    let idle = s
        .add_task(run, "idle", 3, t0() + Duration::seconds(1))
        .await
        .unwrap();
    let ready = s
        .add_task(run, "queued", 3, t0() + Duration::seconds(2))
        .await
        .unwrap();
    let a = s.claim_task("w1", TTL, t0()).await.unwrap().unwrap();
    assert_eq!(a.task_id, busy);
    s.begin_effect(a.attempt_id, a.fencing_token, "call-1", t0())
        .await
        .unwrap();
    let b = s.claim_task("w2", TTL, t0()).await.unwrap().unwrap();
    assert_eq!(b.task_id, idle);

    let rep = s.cancel_run(run, t0()).await.unwrap();
    assert_eq!((rep.unknown_effect_tasks, rep.cancelled), (1, 2));
    assert_eq!(
        s.task_info(busy).await.unwrap().unwrap().state,
        "UNKNOWN_EFFECT"
    );
    assert_eq!(s.task_info(idle).await.unwrap().unwrap().state, "CANCELLED");
    assert_eq!(
        s.task_info(ready).await.unwrap().unwrap().state,
        "CANCELLED"
    );
    assert_eq!(
        s.unknown_effects().await.unwrap(),
        vec![(busy, "call-1".to_owned())]
    );
    // No new dispatch, no new tasks, workers learn they must stop, a second cancel is refused.
    assert!(s.claim_task("w3", TTL, t0()).await.unwrap().is_none());
    assert_eq!(
        code(&s.add_task(run, "late", 1, t0()).await.unwrap_err()),
        "run.not_active"
    );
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
            &s.heartbeat(a.attempt_id, a.fencing_token, TTL, t0())
                .await
                .unwrap_err()
        ),
        "lease.stale"
    );
    assert_eq!(
        code(&s.cancel_run(run, t0()).await.unwrap_err()),
        "run.not_active"
    );
    // Resolving the uncertain effect of a cancelled run closes the task as CANCELLED, never READY.
    s.resolve_effect(busy, "call-1", Observation::Absent, t0())
        .await
        .unwrap();
    assert_eq!(s.task_info(busy).await.unwrap().unwrap().state, "CANCELLED");
    assert!(s.claim_task("w3", TTL, t0()).await.unwrap().is_none());
    assert!(s.verify_audit(None).await.unwrap().records >= 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_principal_cannot_obtain_new_execution_leases() {
    let (_cl, s, run) = setup().await;
    s.add_task(run, "t", 3, t0()).await.unwrap();
    s.revoke_principal("agent-1", t0()).await.unwrap();
    assert!(s.claim_task("w1", TTL, t0()).await.unwrap().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_workers_never_share_a_task_and_tokens_are_unique() {
    let (_cl, s, run) = setup().await;
    for i in 0..20 {
        s.add_task(run, "t", 3, t0() + Duration::milliseconds(i))
            .await
            .unwrap();
    }
    let mut hs = Vec::new();
    for w in 0..8 {
        let s = s.clone();
        hs.push(tokio::spawn(async move {
            let mut got = Vec::new();
            while let Some(c) = s.claim_task(&format!("w{w}"), TTL, t0()).await.unwrap() {
                got.push((c.task_id, c.fencing_token));
            }
            got
        }));
    }
    let mut all = Vec::new();
    for h in hs {
        all.extend(h.await.unwrap());
    }
    assert_eq!(all.len(), 20);
    let tasks: std::collections::HashSet<_> = all.iter().map(|x| x.0).collect();
    let tokens: std::collections::HashSet<_> = all.iter().map(|x| x.1).collect();
    assert_eq!((tasks.len(), tokens.len()), (20, 20));
}

#[tokio::test(flavor = "multi_thread")]
async fn forced_shutdown_reconciliation_revokes_every_active_lease() {
    let (_cl, s, run) = setup().await;
    let t1 = s.add_task(run, "a", 3, t0()).await.unwrap();
    let t2 = s
        .add_task(run, "b", 3, t0() + Duration::seconds(1))
        .await
        .unwrap();
    let a = s.claim_task("w", TTL, t0()).await.unwrap().unwrap();
    s.begin_effect(a.attempt_id, a.fencing_token, "k", t0())
        .await
        .unwrap();
    s.claim_task("w", TTL, t0()).await.unwrap().unwrap();
    // Leases are still valid, but the Core restarted: all of them are revoked (REQ-RUN-004).
    let rep = s
        .reconcile_leases(t0() + Duration::seconds(1), true)
        .await
        .unwrap();
    assert_eq!(
        (rep.expired_attempts, rep.unknown_effect_tasks, rep.requeued),
        (2, 1, 1)
    );
    assert_eq!(
        s.task_info(t1).await.unwrap().unwrap().state,
        "UNKNOWN_EFFECT"
    );
    assert_eq!(s.task_info(t2).await.unwrap().unwrap().state, "RETRY_WAIT");
    // Idempotent: a second pass finds nothing.
    assert_eq!(
        s.reconcile_leases(t0() + Duration::seconds(2), true)
            .await
            .unwrap()
            .expired_attempts,
        0
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transient_failure_waits_out_a_growing_capped_backoff() {
    let (_cl, s, run) = setup().await;
    let task = s.add_task(run, "flaky", 8, t0()).await.unwrap();
    let salt = u64::from_le_bytes(task.as_bytes()[..8].try_into().unwrap());
    let mut now = t0();
    for n in 1..=7u32 {
        let a = s.claim_task("w", TTL, now).await.unwrap().unwrap();
        assert_eq!(
            s.complete_attempt(
                a.attempt_id,
                a.fencing_token,
                AttemptOutcome::TransientFailure,
                now
            )
            .await
            .unwrap(),
            "RETRY_WAIT"
        );
        let delay = time::Duration::try_from(jarvis_domain::retry::backoff(n, salt)).unwrap();
        assert!(
            delay <= time::Duration::seconds(60),
            "the cap holds at attempt {n}"
        );
        let just_before = now + delay - time::Duration::milliseconds(5);
        assert!(
            s.claim_task("w", TTL, just_before).await.unwrap().is_none(),
            "attempt {n}: too early"
        );
        now += delay;
    }
    let a = s.claim_task("w", TTL, now).await.unwrap().unwrap();
    assert_eq!(a.task_id, task);
    assert_eq!(
        s.complete_attempt(
            a.attempt_id,
            a.fencing_token,
            AttemptOutcome::TransientFailure,
            now
        )
        .await
        .unwrap(),
        "FAILED",
        "the eighth failure exhausts the attempts"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_past_its_deadline_is_failed_not_dispatched_and_a_retry_that_cannot_finish_in_time_is_dropped()
 {
    let (_cl, s, run) = setup().await;
    // Deadline passes while the task waits: it is failed, not started late.
    let late = s
        .add_task_with_deadline(
            run,
            "late",
            "",
            3,
            Some(t0() + time::Duration::seconds(30)),
            t0(),
        )
        .await
        .unwrap();
    assert!(
        s.claim_task("w", TTL, t0() + time::Duration::seconds(31))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(s.task_info(late).await.unwrap().unwrap().state, "FAILED");

    // A transient failure close to the deadline gives up instead of scheduling a retry beyond it.
    let run2 = s.create_run("agent-1", t0()).await.unwrap();
    let close = s
        .add_task_with_deadline(
            run2,
            "close",
            "",
            5,
            Some(t0() + time::Duration::milliseconds(500)),
            t0(),
        )
        .await
        .unwrap();
    let a = s.claim_task("w", TTL, t0()).await.unwrap().unwrap();
    assert_eq!(a.task_id, close);
    assert_eq!(
        s.complete_attempt(
            a.attempt_id,
            a.fencing_token,
            AttemptOutcome::TransientFailure,
            t0()
        )
        .await
        .unwrap(),
        "FAILED",
        "the 1 s backoff would end after the 0.5 s deadline"
    );

    // With room before the deadline the retry is scheduled, and it runs only once the delay passed.
    let run3 = s.create_run("agent-1", t0()).await.unwrap();
    let ok = s
        .add_task_with_deadline(
            run3,
            "ok",
            "",
            5,
            Some(t0() + time::Duration::minutes(10)),
            t0(),
        )
        .await
        .unwrap();
    let a = s.claim_task("w", TTL, t0()).await.unwrap().unwrap();
    assert_eq!(a.task_id, ok);
    assert_eq!(
        s.complete_attempt(
            a.attempt_id,
            a.fencing_token,
            AttemptOutcome::TransientFailure,
            t0()
        )
        .await
        .unwrap(),
        "RETRY_WAIT"
    );
    assert!(s.claim_task("w", TTL, t0()).await.unwrap().is_none());
    assert!(
        s.claim_task("w", TTL, t0() + time::Duration::seconds(5))
            .await
            .unwrap()
            .is_some()
    );
}
