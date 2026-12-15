//! Execution checkpoints, output verification, transition guards and the user profile against a real
//! PostgreSQL (REQ-EXE-001, REQ-EXE-004, REQ-EXE-006, REQ-USR-001..003).
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)]

use std::sync::Arc;

use jarvis_crypto::{Cipher, Keyring};
use jarvis_domain::profile::{Status, relevant};
use jarvis_domain::tool::sha256_hex;
use jarvis_store::{AttemptOutcome, NewMemory, PrincipalKind, Store, StoreError};
use jarvis_testkit::Cluster;
use time::{Duration, OffsetDateTime};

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

const TTL: Duration = Duration::seconds(30);

async fn setup() -> (Cluster, Store) {
    let cl = Cluster::start();
    let cipher = Arc::new(Cipher::new(Keyring::generate(1).unwrap()));
    let s = Store::connect(&cl.config(), 8).unwrap().with_cipher(cipher);
    s.migrate().await.unwrap();
    s.register_principal("owner", PrincipalKind::OwnerDevice, t0())
        .await
        .unwrap();
    (cl, s)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retry_resumes_from_the_last_committed_checkpoint_and_a_stale_worker_cannot_move_it() {
    let (_cl, s) = setup().await;
    let run = s.create_run("owner", t0()).await.unwrap();
    let task = s.add_task(run, "long", 3, t0()).await.unwrap();
    let a = s.claim_task("w1", TTL, t0()).await.unwrap().unwrap();
    assert_eq!(
        s.task_checkpoint(task).await.unwrap(),
        None,
        "nothing committed yet"
    );
    let h1 = sha256_hex(b"step-1 output");
    s.record_checkpoint(a.attempt_id, a.fencing_token, "step-1", &h1, t0())
        .await
        .unwrap();
    let h2 = sha256_hex(b"step-2 output");
    s.record_checkpoint(
        a.attempt_id,
        a.fencing_token,
        "step-2",
        &h2,
        t0() + Duration::seconds(5),
    )
    .await
    .unwrap();
    assert_eq!(
        code(
            &s.record_checkpoint(a.attempt_id, a.fencing_token, "step-3", "nothex", t0())
                .await
                .unwrap_err()
        ),
        "task.bad_checkpoint"
    );

    // The worker dies. After the lease expires the task is retried by another worker, which finds step-2.
    let later = t0() + Duration::seconds(90);
    s.reconcile_leases(later, false).await.unwrap();
    let b = s
        .claim_task("w2", TTL, later + Duration::seconds(1))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(b.task_id, task);
    assert_eq!(
        s.task_checkpoint(task).await.unwrap(),
        Some(("step-2".into(), h2.clone()))
    );
    assert_eq!(
        s.task_info(task).await.unwrap().unwrap().attempts,
        2,
        "attempt counter is kept"
    );
    // The old worker cannot overwrite the checkpoint any more.
    let stale = s
        .record_checkpoint(a.attempt_id, a.fencing_token, "step-9", &h1, later)
        .await
        .unwrap_err();
    assert_eq!(code(&stale), "lease.stale");
    assert_eq!(s.task_checkpoint(task).await.unwrap().unwrap().0, "step-2");
    s.complete_attempt(
        b.attempt_id,
        b.fencing_token,
        AttemptOutcome::Succeeded,
        later + Duration::seconds(2),
    )
    .await
    .unwrap();
    assert_eq!(s.task_info(task).await.unwrap().unwrap().state, "SUCCEEDED");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_incorrect_output_hash_prevents_success() {
    let (_cl, s) = setup().await;
    let run = s.create_run("owner", t0()).await.unwrap();
    let good = sha256_hex(b"expected bytes");
    let task = s.add_task(run, "produce", 3, t0()).await.unwrap();
    s.expect_output_hash(task, &good).await.unwrap();
    assert_eq!(
        code(&s.expect_output_hash(task, "xyz").await.unwrap_err()),
        "task.bad_hash"
    );
    let a = s.claim_task("w1", TTL, t0()).await.unwrap().unwrap();
    assert_eq!(
        code(&s.expect_output_hash(task, &good).await.unwrap_err()),
        "task.not_ready"
    );
    // The worker claims success with a different output: the task fails, the run does not succeed.
    s.record_checkpoint(
        a.attempt_id,
        a.fencing_token,
        "done",
        &sha256_hex(b"other bytes"),
        t0(),
    )
    .await
    .unwrap();
    s.complete_attempt(
        a.attempt_id,
        a.fencing_token,
        AttemptOutcome::Succeeded,
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(s.task_info(task).await.unwrap().unwrap().state, "FAILED");
    assert_eq!(s.run_state(run).await.unwrap().as_deref(), Some("ACTIVE"));

    // A task whose output matches succeeds, and so does the run.
    let run2 = s.create_run("owner", t0()).await.unwrap();
    let ok = s.add_task(run2, "produce", 3, t0()).await.unwrap();
    s.expect_output_hash(ok, &good).await.unwrap();
    let b = s.claim_task("w1", TTL, t0()).await.unwrap().unwrap();
    s.record_checkpoint(b.attempt_id, b.fencing_token, "done", &good, t0())
        .await
        .unwrap();
    s.complete_attempt(
        b.attempt_id,
        b.fencing_token,
        AttemptOutcome::Succeeded,
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(s.task_info(ok).await.unwrap().unwrap().state, "SUCCEEDED");
    assert_eq!(
        s.run_state(run2).await.unwrap().as_deref(),
        Some("SUCCEEDED")
    );
    // No expectation and no output at all is not "wrong output": existing behaviour is unchanged.
    let run3 = s.create_run("owner", t0()).await.unwrap();
    let plain = s.add_task(run3, "plain", 3, t0()).await.unwrap();
    let c = s.claim_task("w1", TTL, t0()).await.unwrap().unwrap();
    s.complete_attempt(
        c.attempt_id,
        c.fencing_token,
        AttemptOutcome::Succeeded,
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(
        s.task_info(plain).await.unwrap().unwrap().state,
        "SUCCEEDED"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_transitions_and_expired_lease_mutations_fail_and_revisions_only_grow() {
    let (_cl, s) = setup().await;
    let run = s.create_run("owner", t0()).await.unwrap();
    let task = s.add_task(run, "t", 3, t0()).await.unwrap();
    let r0 = s.task_info(task).await.unwrap().unwrap().revision;
    let a = s.claim_task("w1", TTL, t0()).await.unwrap().unwrap();
    let r1 = s.task_info(task).await.unwrap().unwrap().revision;
    assert!(r1 > r0, "claiming is a recorded transition");
    // Mutations after the lease expired fail on every path.
    let late = t0() + TTL + Duration::seconds(1);
    for e in [
        s.heartbeat(a.attempt_id, a.fencing_token, TTL, late)
            .await
            .map(|_| ())
            .unwrap_err(),
        s.begin_effect(a.attempt_id, a.fencing_token, "k", late)
            .await
            .map(|_| ())
            .unwrap_err(),
        s.record_checkpoint(a.attempt_id, a.fencing_token, "s", &sha256_hex(b"x"), late)
            .await
            .unwrap_err(),
        s.complete_attempt(
            a.attempt_id,
            a.fencing_token,
            AttemptOutcome::Succeeded,
            late,
        )
        .await
        .map(|_| ())
        .unwrap_err(),
    ] {
        assert_eq!(code(&e), "lease.stale");
    }
    assert_eq!(
        s.task_info(task).await.unwrap().unwrap().state,
        "LEASED",
        "nothing moved"
    );
    // Invalid transitions: completing twice, and completing with the wrong token.
    s.complete_attempt(
        a.attempt_id,
        a.fencing_token,
        AttemptOutcome::Succeeded,
        t0() + Duration::seconds(1),
    )
    .await
    .unwrap();
    let r2 = s.task_info(task).await.unwrap().unwrap().revision;
    assert!(r2 > r1);
    let twice = s
        .complete_attempt(
            a.attempt_id,
            a.fencing_token,
            AttemptOutcome::PermanentFailure,
            t0() + Duration::seconds(2),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&twice), "lease.stale");
    assert_eq!(
        s.task_info(task).await.unwrap().unwrap().state,
        "SUCCEEDED",
        "a finished task cannot be failed afterwards"
    );
    assert!(
        s.claim_task("w2", TTL, t0() + Duration::seconds(3))
            .await
            .unwrap()
            .is_none(),
        "a finished task is never dispatched"
    );
    assert_eq!(s.task_info(task).await.unwrap().unwrap().revision, r2);
}

fn mem<'a>(content: &'a str, kind: &'a str, confirmed: bool, class: &'a str) -> NewMemory<'a> {
    NewMemory {
        principal: "owner",
        mtype: "user",
        scope: "global",
        classification: class,
        content,
        source_kind: kind,
        source_ref: "chat:1",
        confirmed,
        confidence: Some(0.9),
        retention_days: None,
        valid_until: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_profile_keeps_explicit_corrections_excludes_unapproved_sensitive_inferences_and_obeys_the_switch()
 {
    let (_cl, s) = setup().await;
    // An inference first, then the owner states the opposite: the explicit record wins, the inference stays.
    let inferred = s
        .remember(&mem("casual", "inferred", false, "internal"), t0())
        .await
        .unwrap()
        .memory_id;
    s.set_memory_attribute("owner", inferred, "tone")
        .await
        .unwrap();
    let stated = s
        .remember(
            &mem("formal", "owner_stated", true, "internal"),
            t0() - Duration::days(30),
        )
        .await
        .unwrap()
        .memory_id;
    s.set_memory_attribute("owner", stated, "tone")
        .await
        .unwrap();
    let p = s
        .user_profile("owner", t0() + Duration::days(1))
        .await
        .unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(
        (p[0].winner.value.as_str(), p[0].status),
        ("formal", Status::Explicit)
    );
    assert_eq!(
        p[0].overridden.len(),
        1,
        "the inference is kept for inspection, not applied"
    );
    // The owner corrects the explicit record: a new version, still explicit, still wins, history kept.
    s.correct_memory(
        "owner",
        stated,
        "friendly",
        "owner correction",
        t0() + Duration::days(2),
    )
    .await
    .unwrap();
    let p = s
        .user_profile("owner", t0() + Duration::days(3))
        .await
        .unwrap();
    assert_eq!(
        (p[0].winner.value.as_str(), p[0].winner.revision),
        ("friendly", 2)
    );
    let hist = s.export_memories("owner").await.unwrap();
    assert!(
        hist.iter()
            .any(|(m, h)| m.memory_id == stated && h.len() == 1),
        "versioned update"
    );

    // Sensitive attributes: an inference is excluded; one the owner stated is allowed.
    let health = s
        .remember(&mem("has asthma", "inferred", false, "sensitive"), t0())
        .await
        .unwrap()
        .memory_id;
    s.set_memory_attribute("owner", health, "health")
        .await
        .unwrap();
    assert!(
        !s.user_profile("owner", t0())
            .await
            .unwrap()
            .iter()
            .any(|f| f.winner.key == "health")
    );
    let said = s
        .remember(&mem("vegetarian", "owner_stated", false, "sensitive"), t0())
        .await
        .unwrap()
        .memory_id;
    s.set_memory_attribute("owner", said, "diet").await.unwrap();
    assert!(
        s.user_profile("owner", t0())
            .await
            .unwrap()
            .iter()
            .any(|f| f.winner.key == "diet")
    );
    assert_eq!(
        code(
            &s.set_memory_attribute("owner", said, "Bad Key")
                .await
                .unwrap_err()
        ),
        "profile.bad_key"
    );

    // Task relevance: a weather request carries no diet or health data.
    let lang = s
        .remember(&mem("italian", "owner_stated", true, "internal"), t0())
        .await
        .unwrap()
        .memory_id;
    s.set_memory_attribute("owner", lang, "language")
        .await
        .unwrap();
    let fields = s
        .user_profile("owner", t0() + Duration::days(3))
        .await
        .unwrap();
    let keys: Vec<_> = relevant(&fields, "what is the weather in Rome", 5)
        .iter()
        .map(|f| f.winner.key.clone())
        .collect();
    assert_eq!(
        keys,
        ["language", "tone"],
        "communication style only, no diet or health"
    );

    // Disabling personalization removes the profile entirely; turning it on brings it back.
    s.set_personalization("owner", false, t0()).await.unwrap();
    assert!(!s.personalization_enabled("owner").await.unwrap());
    assert!(
        s.user_profile("owner", t0() + Duration::days(3))
            .await
            .unwrap()
            .is_empty()
    );
    s.set_personalization("owner", true, t0()).await.unwrap();
    assert!(
        !s.user_profile("owner", t0() + Duration::days(3))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(s.verify_audit(None).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_exported_memory_round_trips_into_another_installation_with_ids_classification_and_history()
 {
    let (_cl, a) = setup().await;
    let id = a
        .remember(&mem("vegetarian", "owner_stated", true, "sensitive"), t0())
        .await
        .unwrap()
        .memory_id;
    a.correct_memory(
        "owner",
        id,
        "vegan",
        "owner correction",
        t0() + Duration::days(1),
    )
    .await
    .unwrap();
    let plain = a
        .remember(&mem("likes jazz", "conversation", false, "internal"), t0())
        .await
        .unwrap()
        .memory_id;
    let exported = a.export_memories("owner").await.unwrap();
    assert_eq!(exported.len(), 2);

    // A different installation with its own key: sealed bytes are not portable, the content is.
    let (_cl2, b) = setup().await;
    for (m, hist) in &exported {
        assert!(b.import_memory(m, hist, t0()).await.unwrap());
    }
    let back = b.export_memories("owner").await.unwrap();
    assert_eq!(back.len(), 2);
    for (orig, hist) in &exported {
        let (m, h) = back
            .iter()
            .find(|(m, _)| m.memory_id == orig.memory_id)
            .expect("same id");
        assert_eq!(
            (m.classification.as_str(), m.content.as_str(), m.revision),
            (
                orig.classification.as_str(),
                orig.content.as_str(),
                orig.revision
            )
        );
        assert_eq!(
            (m.source_kind.as_str(), m.source_ref.as_str(), m.confirmed),
            (
                orig.source_kind.as_str(),
                orig.source_ref.as_str(),
                orig.confirmed
            )
        );
        assert_eq!(
            h.iter()
                .map(|x| (x.0, x.1.clone(), x.2.clone()))
                .collect::<Vec<_>>(),
            hist.iter()
                .map(|x| (x.0, x.1.clone(), x.2.clone()))
                .collect::<Vec<_>>()
        );
    }
    assert!(
        back.iter()
            .any(|(m, h)| m.memory_id == id && m.content == "vegan" && h[0].1 == "vegetarian")
    );
    assert!(back.iter().any(|(m, _)| m.memory_id == plain));
    // Importing again changes nothing; a forgotten id is refused.
    for (m, hist) in &exported {
        assert!(
            !b.import_memory(m, hist, t0()).await.unwrap(),
            "duplicate import is a no-op"
        );
    }
    assert!(b.forget_memory("owner", plain, t0()).await.unwrap());
    let (m, hist) = exported.iter().find(|(m, _)| m.memory_id == plain).unwrap();
    assert!(
        !b.import_memory(m, hist, t0()).await.unwrap(),
        "a deleted memory is not re-imported"
    );
    assert_eq!(b.export_memories("owner").await.unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contradictory_fact_is_flagged_and_never_silently_overwritten() {
    let (_cl, s) = setup().await;
    let a = s
        .remember(
            &mem("lives in Rome", "owner_stated", true, "internal"),
            t0(),
        )
        .await
        .unwrap()
        .memory_id;
    s.set_memory_attribute("owner", a, "city").await.unwrap();
    assert!(s.memory_conflicts("owner", t0()).await.unwrap().is_empty());
    // A later conversation claims something else: stored next to the first, not over it.
    let b = s
        .remember(
            &mem("lives in Milan", "conversation", false, "internal"),
            t0() + Duration::days(5),
        )
        .await
        .unwrap()
        .memory_id;
    s.set_memory_attribute("owner", b, "city").await.unwrap();
    // The same value again is a duplicate, not a conflict.
    let dup = s
        .remember(
            &mem("Lives in Rome ", "inferred", false, "internal"),
            t0() + Duration::days(6),
        )
        .await
        .unwrap()
        .memory_id;
    s.set_memory_attribute("owner", dup, "city").await.unwrap();
    let c = s
        .memory_conflicts("owner", t0() + Duration::days(7))
        .await
        .unwrap();
    assert_eq!(c.len(), 1);
    assert_eq!(
        (c[0].0.as_str(), c[0].1.as_str(), c[0].2.len()),
        ("global", "city", 2)
    );
    let both: Vec<_> = c[0]
        .2
        .iter()
        .map(|x| (x.value.trim().to_lowercase(), x.source_kind.clone()))
        .collect();
    assert!(
        both.contains(&("lives in rome".into(), "owner_stated".into()))
            && both.contains(&("lives in milan".into(), "conversation".into()))
    );
    // Every record is still there with its provenance; the profile prefers the explicit one but keeps the rest.
    let p = s
        .user_profile("owner", t0() + Duration::days(7))
        .await
        .unwrap();
    assert_eq!(p[0].winner.value, "lives in Rome");
    assert_eq!(p[0].overridden.len(), 1);
    // The owner resolves it by correcting the odd one out, with the history kept.
    s.correct_memory(
        "owner",
        b,
        "lives in Rome",
        "owner resolved the conflict",
        t0() + Duration::days(8),
    )
    .await
    .unwrap();
    assert!(
        s.memory_conflicts("owner", t0() + Duration::days(9))
            .await
            .unwrap()
            .is_empty()
    );
    let hist = s.export_memories("owner").await.unwrap();
    assert!(
        hist.iter()
            .any(|(m, h)| m.memory_id == b && h.iter().any(|x| x.1 == "lives in Milan")),
        "the claim that was replaced is retained"
    );
}
