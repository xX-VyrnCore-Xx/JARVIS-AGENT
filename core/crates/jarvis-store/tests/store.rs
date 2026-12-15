//! Integration tests against a REAL, throwaway PostgreSQL 17 cluster (no mocks).
//! Needs PostgreSQL server binaries: set JARVIS_PG_BIN or install postgresql@17.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use jarvis_contracts::v1::{CommandEnvelope, ErrorClass};
use jarvis_domain::Clock;
use jarvis_store::{CommandOutcome, Store, StoreError};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
use tokio_postgres::{Config, NoTls};

struct Fixed(OffsetDateTime);
impl Clock for Fixed {
    fn now(&self) -> OffsetDateTime {
        self.0
    }
}

fn now() -> OffsetDateTime {
    OffsetDateTime::parse(
        "2026-12-15T12:00:00Z",
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap()
}

const AGG: &str = "c1d2e3f4-0a1b-4c2d-8e3f-4a5b6c7d8e04";

fn cmd(id: &str, agg: &str, expected: u64, payload: &[u8]) -> CommandEnvelope {
    CommandEnvelope {
        command_id: id.into(),
        principal_id: "owner-device-01".into(),
        correlation_id: "5d1c6a8e-9a53-4f56-8f0f-1e8a9a3f2b02".into(),
        schema_version: 1,
        expected_revision: expected,
        deadline: Some(prost_types::Timestamp {
            seconds: now().unix_timestamp() + 30,
            nanos: 0,
        }),
        command_type: "test.append".into(),
        payload: payload.to_vec(),
        aggregate_id: agg.into(),
    }
}

const C1: &str = "0b6f7e0e-2f55-4c40-9d1f-6f1f3a1a7c01";
const C2: &str = "0b6f7e0e-2f55-4c40-9d1f-6f1f3a1a7c02";
const C3: &str = "0b6f7e0e-2f55-4c40-9d1f-6f1f3a1a7c03";

async fn setup() -> (Cluster, Store) {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 16).unwrap();
    store.migrate().await.unwrap();
    (cl, store)
}

async fn count(cl: &Cluster, sql: &str) -> i64 {
    let (c, conn) = cl.config().connect(NoTls).await.unwrap();
    tokio::spawn(conn);
    c.query_one(sql, &[]).await.unwrap().get(0)
}

#[tokio::test(flavor = "multi_thread")]
async fn apply_then_replay_returns_recorded_outcome() {
    let (cl, store) = setup().await;
    let clock = Fixed(now());
    let first = store.execute(&cmd(C1, AGG, 0, b"a"), &clock).await.unwrap();
    assert_eq!(first.outcome, CommandOutcome::Applied { revision: 1 });
    assert!(!first.replayed);
    let again = store.execute(&cmd(C1, AGG, 0, b"a"), &clock).await.unwrap();
    assert_eq!(again.outcome, CommandOutcome::Applied { revision: 1 });
    assert!(again.replayed);
    assert_eq!(count(&cl, "select count(*) from core.event").await, 1);
    assert_eq!(count(&cl, "select count(*) from core.outbox").await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn stale_revision_is_conflict_recorded_and_replayable() {
    let (cl, store) = setup().await;
    let clock = Fixed(now());
    store.execute(&cmd(C1, AGG, 0, b"a"), &clock).await.unwrap(); // rev 1
    store.execute(&cmd(C2, AGG, 1, b"b"), &clock).await.unwrap(); // rev 2
    let stale = store.execute(&cmd(C3, AGG, 1, b"c"), &clock).await.unwrap();
    let expect = CommandOutcome::Rejected {
        class: ErrorClass::Conflict,
        code: "command.stale_revision".into(),
        revision: 2,
    };
    assert_eq!(stale.outcome, expect);
    let replay = store.execute(&cmd(C3, AGG, 1, b"c"), &clock).await.unwrap();
    assert_eq!((replay.outcome, replay.replayed), (expect, true));
    assert_eq!(count(&cl, "select count(*) from core.event").await, 2);
    assert_eq!(count(&cl, "select max(sequence) from core.event").await, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn command_id_reuse_with_different_content_conflicts() {
    let (_cl, store) = setup().await;
    let clock = Fixed(now());
    store.execute(&cmd(C1, AGG, 0, b"a"), &clock).await.unwrap();
    let err = store
        .execute(&cmd(C1, AGG, 0, b"DIFFERENT"), &clock)
        .await
        .unwrap_err();
    match err {
        StoreError::Rejected(e) => {
            assert_eq!(
                (e.class, e.code),
                (ErrorClass::Conflict, "command.id_reuse")
            );
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_duplicates_apply_exactly_once() {
    let (cl, store) = setup().await;
    let store = Arc::new(store);
    let mut tasks = Vec::new();
    for _ in 0..16 {
        let s = store.clone();
        tasks.push(tokio::spawn(async move {
            s.execute(&cmd(C1, AGG, 0, b"a"), &Fixed(now()))
                .await
                .unwrap()
        }));
    }
    let mut fresh = 0;
    for t in tasks {
        let r = t.await.unwrap();
        assert_eq!(r.outcome, CommandOutcome::Applied { revision: 1 });
        fresh += i32::from(!r.replayed);
    }
    assert_eq!(fresh, 1, "exactly one execution may be non-replayed");
    assert_eq!(count(&cl, "select count(*) from core.event").await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_distinct_commands_serialize_into_gapless_sequence() {
    let (cl, store) = setup().await;
    let store = Arc::new(store);
    let mut tasks = Vec::new();
    for i in 0..20u32 {
        let s = store.clone();
        tasks.push(tokio::spawn(async move {
            let id = format!("0b6f7e0e-2f55-4c40-9d1f-6f1f3a1b{i:04x}");
            s.execute(&cmd(&id, AGG, 0, &i.to_be_bytes()), &Fixed(now()))
                .await
                .unwrap()
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    assert_eq!(count(&cl, "select count(*) from core.event").await, 20);
    assert_eq!(count(&cl, "select max(sequence) from core.event").await, 20);
    assert_eq!(count(&cl, "select revision from core.aggregate").await, 20);
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_envelope_has_no_side_effects() {
    let (cl, store) = setup().await;
    let mut expired = cmd(C1, AGG, 0, b"a");
    expired.deadline = Some(prost_types::Timestamp {
        seconds: now().unix_timestamp() - 1,
        nanos: 0,
    });
    for bad in [
        expired,
        cmd("not-a-uuid", AGG, 0, b"a"),
        cmd(C1, "", 0, b"a"),
    ] {
        assert!(matches!(
            store.execute(&bad, &Fixed(now())).await,
            Err(StoreError::Rejected(_))
        ));
    }
    assert_eq!(
        count(&cl, "select count(*) from core.command_ledger").await,
        0
    );
    assert_eq!(count(&cl, "select count(*) from core.aggregate").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn schema_enforces_unique_aggregate_sequence() {
    let (cl, store) = setup().await;
    store
        .execute(&cmd(C1, AGG, 0, b"a"), &Fixed(now()))
        .await
        .unwrap();
    let (c, conn) = cl.config().connect(NoTls).await.unwrap();
    tokio::spawn(conn);
    let dup = c
        .execute(
            "insert into core.event select gen_random_uuid(), aggregate_id, sequence, event_type,
                    causation_id, classification, schema_version, payload, occurred_at from core.event",
            &[],
        )
        .await;
    assert!(
        dup.is_err(),
        "duplicate (aggregate_id, sequence) must be rejected by the schema"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn migrations_are_idempotent_and_tamper_evident() {
    let (cl, store) = setup().await;
    store.migrate().await.unwrap();
    let (c, conn) = cl.config().connect(NoTls).await.unwrap();
    tokio::spawn(conn);
    c.execute(
        "update public.schema_migration set checksum = '\\x00'::bytea",
        &[],
    )
    .await
    .unwrap();
    assert!(matches!(
        store.migrate().await,
        Err(StoreError::MigrationChecksum(_))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn plaintext_tcp_is_refused() {
    let mut c = Config::new();
    c.host("127.0.0.1").user("x");
    assert!(matches!(
        Store::connect(&c, 1),
        Err(StoreError::Insecure(_))
    ));
    assert!(matches!(
        Store::connect(&Config::new(), 1),
        Err(StoreError::Insecure(_))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn ping_fails_when_database_is_down() {
    let (cl, store) = setup().await;
    store.ping().await.unwrap();
    cl.stop();
    assert!(
        store.ping().await.is_err(),
        "readiness must fail when the DB is unavailable"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn authorization_is_default_deny_with_revocation_and_deny_override() {
    use jarvis_domain::{Decision, Effect};
    let (_cl, store) = setup().await;
    let t = now();
    let act = "test.append";
    // Unknown principal.
    assert_eq!(
        store.authorize("p1", act).await.unwrap(),
        Decision::DenyPrincipal
    );
    store
        .register_principal("p1", jarvis_store::PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    // Registered but no rule: default deny.
    assert_eq!(
        store.authorize("p1", act).await.unwrap(),
        Decision::DenyDefault
    );
    let r1 = store.add_rule("p1", act, Effect::Allow, t).await.unwrap();
    assert_eq!(store.authorize("p1", act).await.unwrap(), Decision::Allow);
    // Other action stays denied; other principal stays denied (no cross-scope leakage).
    assert_eq!(
        store.authorize("p1", "other.action").await.unwrap(),
        Decision::DenyDefault
    );
    store
        .register_principal("p2", jarvis_store::PrincipalKind::Agent, t)
        .await
        .unwrap();
    assert_eq!(
        store.authorize("p2", act).await.unwrap(),
        Decision::DenyDefault
    );
    // Deny overrides allow and the policy revision advances.
    let r2 = store.add_rule("p1", act, Effect::Deny, t).await.unwrap();
    assert!(r2 > r1);
    assert_eq!(
        store.authorize("p1", act).await.unwrap(),
        Decision::DenyExplicit
    );
    // Revocation wins over everything.
    store.revoke_principal("p1", t).await.unwrap();
    assert_eq!(
        store.authorize("p1", act).await.unwrap(),
        Decision::DenyPrincipal
    );
    // Re-registering does not un-revoke.
    store
        .register_principal("p1", jarvis_store::PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    assert_eq!(
        store.authorize("p1", act).await.unwrap(),
        Decision::DenyPrincipal
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn authorize_errors_when_policy_store_is_down() {
    let (cl, store) = setup().await;
    cl.stop();
    assert!(
        store.authorize("p1", "x").await.is_err(),
        "callers must map this to deny"
    );
}

async fn raw(cl: &Cluster) -> tokio_postgres::Client {
    let (c, conn) = cl.config().connect(NoTls).await.unwrap();
    tokio::spawn(conn);
    c
}

async fn seeded_audit() -> (Cluster, Store) {
    use jarvis_domain::Effect;
    let (cl, store) = setup().await;
    let t = now();
    store
        .register_principal("p1", jarvis_store::PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    store.add_rule("p1", "a.b", Effect::Allow, t).await.unwrap();
    let d = store.authorize("p1", "a.b").await.unwrap();
    store.audit_decision("p1", "a.b", d, t).await.unwrap();
    store.revoke_principal("p1", t).await.unwrap();
    (cl, store)
}

#[tokio::test(flavor = "multi_thread")]
async fn audit_chain_verifies_and_policy_changes_are_audited() {
    let (cl, store) = seeded_audit().await;
    let r = store.verify_audit(None).await.unwrap();
    assert_eq!(r.records, 4); // registered, rule_added, decision, revoked
    assert_eq!(
        count(
            &cl,
            "select count(*) from security.audit_log where action = 'policy.rule_added'"
        )
        .await,
        1
    );
    let key = b"anchor-key-material-for-tests-only";
    let anchor = store.audit_anchor(key).await.unwrap();
    store
        .verify_audit(Some((&anchor, key.as_slice())))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn audit_log_is_append_only_for_ordinary_sql() {
    let (cl, _store) = seeded_audit().await;
    let c = raw(&cl).await;
    assert!(
        c.execute("update security.audit_log set outcome = 'x'", &[])
            .await
            .is_err()
    );
    assert!(
        c.execute("delete from security.audit_log", &[])
            .await
            .is_err()
    );
    assert!(c.execute("truncate security.audit_log", &[]).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn superuser_tampering_is_detected_by_chain_and_by_anchor() {
    let key = b"anchor-key-material-for-tests-only";
    // Modified record.
    let (cl, store) = seeded_audit().await;
    let anchor = store.audit_anchor(key).await.unwrap();
    let c = raw(&cl).await;
    c.batch_execute(
        "alter table security.audit_log disable trigger user;
                     update security.audit_log set outcome = 'tampered' where seq = 3",
    )
    .await
    .unwrap();
    assert!(matches!(
        store.verify_audit(None).await,
        Err(StoreError::AuditViolation(_))
    ));
    drop((c, store, cl));

    // Removed tail, with head rewritten to hide it: only the anchor exposes it.
    let (cl, store) = seeded_audit().await;
    let anchor2 = store.audit_anchor(key).await.unwrap();
    let c = raw(&cl).await;
    c.batch_execute("alter table security.audit_log disable trigger user;
                     delete from security.audit_log where seq = 4;
                     update security.audit_head set seq = 3, hash = (select hash from security.audit_log where seq = 3)").await.unwrap();
    store
        .verify_audit(None)
        .await
        .expect("chain alone is internally consistent");
    assert!(matches!(
        store.verify_audit(Some((&anchor2, key.as_slice()))).await,
        Err(StoreError::AuditViolation("records removed after anchor"))
    ));
    // Forged anchor (wrong key) is rejected.
    assert!(matches!(
        store
            .verify_audit(Some((&anchor2, b"wrong-key".as_slice())))
            .await,
        Err(StoreError::AuditViolation("anchor signature invalid"))
    ));
    let _ = anchor;
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_audit_appends_keep_a_valid_chain() {
    let (_cl, store) = setup().await;
    let store = Arc::new(store);
    let mut tasks = Vec::new();
    for i in 0..25 {
        let s = store.clone();
        tasks.push(tokio::spawn(async move {
            let subject = format!("s{i}");
            s.audit(
                &jarvis_store::AuditEvent {
                    actor: "t",
                    action: "test",
                    subject: &subject,
                    outcome: "ok",
                },
                now(),
            )
            .await
            .unwrap();
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    assert_eq!(store.verify_audit(None).await.unwrap().records, 25);
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_code_is_single_use_expiring_and_grants_nothing() {
    use jarvis_domain::Decision;
    use jarvis_store::PrincipalKind;
    let (cl, store) = setup().await;
    let t = now();
    let code = store
        .create_pairing("phone", PrincipalKind::OwnerDevice, 60, t)
        .await
        .unwrap();
    assert_eq!(
        count(
            &cl,
            "select count(*) from security.pairing where code_hash = sha256(convert_to('x','UTF8'))"
        )
        .await,
        0
    );
    // Not stored in clear.
    let c = raw(&cl).await;
    let leaked: i64 = c
        .query_one(
            "select count(*) from security.audit_log where subject like '%' || $1 || '%'",
            &[&code],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(leaked, 0);
    // Before redemption the device is unknown.
    assert_eq!(
        store.authorize("phone", "a.b").await.unwrap(),
        Decision::DenyPrincipal
    );
    assert_eq!(store.redeem_pairing(&code, t).await.unwrap(), "phone");
    // Paired but still default-deny.
    assert_eq!(
        store.authorize("phone", "a.b").await.unwrap(),
        Decision::DenyDefault
    );
    // Replay, wrong code and expired code are identical refusals.
    let replay = store.redeem_pairing(&code, t).await.unwrap_err();
    let unknown = store.redeem_pairing("deadbeef", t).await.unwrap_err();
    for e in [replay, unknown] {
        match e {
            StoreError::Rejected(d) => assert_eq!(
                (d.class, d.code),
                (ErrorClass::PermissionDenied, "pairing.invalid")
            ),
            other => panic!("unexpected {other:?}"),
        }
    }
    let late = store
        .create_pairing("tablet", PrincipalKind::OwnerDevice, 1, t)
        .await
        .unwrap();
    let after = t + time::Duration::seconds(5);
    assert!(matches!(
        store.redeem_pairing(&late, after).await,
        Err(StoreError::Rejected(_))
    ));
    assert_eq!(
        store.authorize("tablet", "a.b").await.unwrap(),
        Decision::DenyPrincipal
    );
    // Rejections are audited and the chain stays valid.
    store.verify_audit(None).await.unwrap();
}

fn aid(n: u32) -> String {
    format!("c1d2e3f4-0a1b-4c2d-8e3f-4a5b6c7d{n:04x}")
}

fn cid(n: u32) -> String {
    format!("0b6f7e0e-2f55-4c40-9d1f-6f1f3a1c{n:04x}")
}

#[tokio::test(flavor = "multi_thread")]
async fn outbox_is_at_least_once_redelivers_after_expired_claim_and_inbox_deduplicates() {
    use time::Duration;
    let (_cl, store) = setup().await;
    let t = now();
    for i in 0..3 {
        store
            .execute(&cmd(&cid(i), &aid(i), 0, b"p"), &Fixed(t))
            .await
            .unwrap();
    }
    let first = store
        .claim_outbox(10, Duration::seconds(30), t)
        .await
        .unwrap();
    assert_eq!(first.len(), 3);
    assert!(first.iter().all(|i| i.attempts == 1));
    // While claimed, nobody else receives them.
    assert!(
        store
            .claim_outbox(10, Duration::seconds(30), t)
            .await
            .unwrap()
            .is_empty()
    );
    // Consumer handles one and acks; the others' claim expires (consumer crashed).
    let local_effects = std::sync::atomic::AtomicU32::new(0);
    for item in &first[..1] {
        if store
            .consume_once("projector", item.event_id, t)
            .await
            .unwrap()
        {
            local_effects.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        store.ack_outbox(item.event_id, t).await.unwrap();
    }
    let later = t + Duration::seconds(31);
    let again = store
        .claim_outbox(10, Duration::seconds(30), later)
        .await
        .unwrap();
    assert_eq!(
        again.len(),
        2,
        "unacked items are redelivered, acked ones are not"
    );
    assert!(again.iter().all(|i| i.attempts == 2));
    // Duplicate delivery of an already-consumed event must not repeat the local mutation.
    for _ in 0..3 {
        if store
            .consume_once("projector", first[0].event_id, later)
            .await
            .unwrap()
        {
            local_effects.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
    assert_eq!(local_effects.load(std::sync::atomic::Ordering::SeqCst), 1);
    // A different consumer is independent.
    assert!(
        store
            .consume_once("indexer", first[0].event_id, later)
            .await
            .unwrap()
    );
    for item in &again {
        store.ack_outbox(item.event_id, later).await.unwrap();
    }
    assert!(
        store
            .claim_outbox(10, Duration::seconds(30), later + Duration::seconds(99))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_claimers_never_share_a_live_claim() {
    use time::Duration;
    let (_cl, store) = setup().await;
    let store = Arc::new(store);
    let t = now();
    for i in 0..30 {
        store
            .execute(&cmd(&cid(i), &aid(i), 0, b"p"), &Fixed(t))
            .await
            .unwrap();
    }
    let mut tasks = Vec::new();
    for _ in 0..6 {
        let s = store.clone();
        tasks.push(tokio::spawn(async move {
            s.claim_outbox(10, Duration::seconds(60), t).await.unwrap()
        }));
    }
    let mut seen = std::collections::HashSet::new();
    for task in tasks {
        for item in task.await.unwrap() {
            assert!(
                seen.insert(item.event_id),
                "event claimed twice concurrently"
            );
        }
    }
    assert_eq!(seen.len(), 30);
}

#[tokio::test(flavor = "multi_thread")]
async fn core_lease_is_exclusive_fenced_and_expires() {
    use time::Duration;
    let (_cl, store) = setup().await;
    let t = now();
    let (a, b) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let ttl = Duration::seconds(30);
    let e1 = store.acquire_core_lease(a, ttl, t).await.unwrap();
    assert_eq!(
        store.acquire_core_lease(a, ttl, t).await.unwrap(),
        e1,
        "same holder keeps its epoch"
    );
    match store.acquire_core_lease(b, ttl, t).await {
        Err(StoreError::Rejected(d)) => assert_eq!(d.code, "runtime.lease_held"),
        other => panic!("unexpected {other:?}"),
    }
    store
        .renew_core_lease(a, ttl, t + Duration::seconds(10))
        .await
        .unwrap();
    assert!(store.renew_core_lease(b, ttl, t).await.is_err());
    // After expiry b takes over with a higher epoch, and a can no longer renew.
    let later = t + Duration::seconds(100);
    let e2 = store.acquire_core_lease(b, ttl, later).await.unwrap();
    assert!(e2 > e1);
    assert!(store.renew_core_lease(a, ttl, later).await.is_err());
    // Release by a non-holder is a no-op; release by the holder frees it.
    store.release_core_lease(a).await.unwrap();
    assert!(store.acquire_core_lease(a, ttl, later).await.is_err());
    store.release_core_lease(b).await.unwrap();
    assert!(store.acquire_core_lease(a, ttl, later).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn recovery_reports_what_the_outbox_still_owes() {
    use time::Duration;
    let (_cl, store) = setup().await;
    let t = now();
    for i in 0..4 {
        store
            .execute(&cmd(&cid(i), &aid(i), 0, b"p"), &Fixed(t))
            .await
            .unwrap();
    }
    let claimed = store
        .claim_outbox(2, Duration::seconds(10), t)
        .await
        .unwrap();
    store.ack_outbox(claimed[0].event_id, t).await.unwrap();
    let rep = store.recover(t + Duration::seconds(60)).await.unwrap();
    assert_eq!((rep.undelivered, rep.expired_claims), (3, 1));
}

/// AT-RUN-003: crash injection. The database is killed (immediate shutdown, no checkpoint) while
/// commands are in flight. After crash recovery every command that was acknowledged as applied must
/// have its event and outbox row, sequences must be gapless, and no outbox row may be orphaned.
#[tokio::test(flavor = "multi_thread")]
async fn crash_mid_flight_loses_no_acknowledged_event() {
    let cl = Cluster::start();
    let store = Arc::new(Store::connect(&cl.config(), 12).unwrap());
    store.migrate().await.unwrap();
    let acked = Arc::new(std::sync::Mutex::new(Vec::<(String, u64)>::new()));
    let mut tasks = Vec::new();
    for i in 0..600u32 {
        let (s, a) = (store.clone(), acked.clone());
        tasks.push(tokio::spawn(async move {
            // 6 aggregates, so sequences interleave.
            let agg = aid(i % 6);
            let id = cid(i);
            if let Ok(r) = s
                .execute(&cmd(&id, &agg, 0, &i.to_be_bytes()), &Fixed(now()))
                .await
                && let CommandOutcome::Applied { revision } = r.outcome
            {
                a.lock().unwrap().push((id, revision));
            }
        }));
    }
    // Crash once ~15% are acknowledged, so many commands are provably still in flight.
    while acked.lock().unwrap().len() < 90 {
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    cl.stop(); // crash: immediate shutdown
    for t in tasks {
        let _ = t.await;
    }
    cl.restart();

    let (c, conn) = cl.config().connect(NoTls).await.unwrap();
    tokio::spawn(conn);
    let acked = acked.lock().unwrap().clone();
    assert!(acked.len() < 600, "the crash must interrupt in-flight work");
    for (id, revision) in &acked {
        let applied: i64 = c
            .query_one(
                "select count(*) from core.command_ledger l
                 join core.event e on e.causation_id = l.command_id
                 join core.outbox o on o.event_id = e.event_id
                 where l.command_id = $1 and e.sequence = $2",
                &[
                    &uuid::Uuid::parse_str(id).unwrap(),
                    &i64::try_from(*revision).unwrap(),
                ],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(
            applied, 1,
            "acknowledged command {id} lost its event or outbox row"
        );
    }
    let orphan_events: i64 = c
        .query_one("select count(*) from core.event e left join core.outbox o using (event_id) where o.event_id is null", &[])
        .await.unwrap().get(0);
    assert_eq!(orphan_events, 0, "event committed without outbox row");
    let gaps: i64 = c
        .query_one(
            "select count(*) from (select aggregate_id, max(sequence) m, count(*) n
                                   from core.event group by aggregate_id) g where m <> n",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(gaps, 0, "sequence gap after crash recovery");
    let rev_mismatch: i64 = c
        .query_one(
            "select count(*) from core.aggregate a
             where a.revision <> (select coalesce(max(sequence), 0) from core.event e where e.aggregate_id = a.aggregate_id)",
            &[],
        )
        .await.unwrap().get(0);
    assert_eq!(
        rev_mismatch, 0,
        "aggregate revision diverged from its event log"
    );
    eprintln!(
        "crash test: {} commands acknowledged before the crash",
        acked.len()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn global_cursor_is_gapless_and_unaffected_by_rollbacks_and_rejections() {
    let (cl, store) = setup().await;
    let store = Arc::new(store);
    let mut tasks = Vec::new();
    for i in 0..40u32 {
        let s = store.clone();
        tasks.push(tokio::spawn(async move {
            // Half target one aggregate with a stale revision after the first, half spread out.
            let agg = aid(i % 8);
            let mut m = cmd(&cid(i), &agg, 0, b"p");
            if i % 5 == 0 {
                m.expected_revision = 999; // stale: rejected, must not consume a cursor
            }
            s.execute(&m, &Fixed(now())).await.unwrap()
        }));
    }
    let mut applied = 0;
    for t in tasks {
        if matches!(t.await.unwrap().outcome, CommandOutcome::Applied { .. }) {
            applied += 1;
        }
    }
    let b = store.stream_bounds().await.unwrap();
    assert_eq!(b.head, applied);
    assert_eq!(
        count(&cl, "select count(distinct global_seq) from core.event").await,
        applied
    );
    assert_eq!(
        count(&cl, "select max(global_seq) from core.event").await,
        applied
    );
    let evs = store.read_events_after(0, 1000).await.unwrap();
    assert!(evs.iter().zip(1i64..).all(|(e, n)| e.cursor == n));
}

/// AT-DAT-001 / AT-SEC-002 (database part): roles enforce write ownership. Each probe runs on a
/// fresh connection under `SET ROLE`, so a compromised holder of that role has exactly this reach.
#[tokio::test(flavor = "multi_thread")]
async fn database_roles_enforce_write_ownership() {
    let (cl, store) = setup().await;
    store
        .register_principal("p1", jarvis_store::PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    store
        .execute(&cmd(C1, AGG, 0, b"a"), &Fixed(now()))
        .await
        .unwrap();

    async fn as_role(cl: &Cluster, role: &str, sql: &str) -> Result<u64, String> {
        let (c, conn) = cl.config().connect(NoTls).await.unwrap();
        tokio::spawn(conn);
        c.batch_execute(&format!("set role {role}")).await.unwrap();
        c.execute(sql, &[]).await.map_err(|e| {
            e.as_db_error()
                .map_or_else(|| e.to_string(), |d| d.message().to_owned())
        })
    }
    let denied = |r: Result<u64, String>| {
        let e = r.expect_err("must be denied");
        assert!(e.contains("permission denied"), "unexpected failure: {e}");
    };

    // Untrusted worker: reads events, nothing else.
    as_role(&cl, "jarvis_worker", "select * from core.event")
        .await
        .unwrap();
    denied(
        as_role(
            &cl,
            "jarvis_worker",
            "insert into core.outbox (event_id, created_at) select event_id, now() from core.event",
        )
        .await,
    );
    denied(as_role(&cl, "jarvis_worker", "select * from security.rule").await);
    denied(
        as_role(
            &cl,
            "jarvis_worker",
            "update security.rule set effect = 'allow'",
        )
        .await,
    );
    denied(as_role(&cl, "jarvis_worker", "select * from security.audit_log").await);
    denied(as_role(&cl, "jarvis_worker", "select * from core.command_ledger").await);

    // Core owner: writes core.*, reads but never writes policy, no deletes, no audit access.
    as_role(
        &cl,
        "jarvis_core_writer",
        "update core.aggregate set updated_at = now()",
    )
    .await
    .unwrap();
    as_role(&cl, "jarvis_core_writer", "select * from security.rule")
        .await
        .unwrap();
    denied(as_role(&cl, "jarvis_core_writer", "insert into security.rule (principal_id, action, effect, revision, created_at) values ('p1','a','allow',1,now())").await);
    denied(
        as_role(
            &cl,
            "jarvis_core_writer",
            "update security.principal set revoked_at = null",
        )
        .await,
    );
    denied(as_role(&cl, "jarvis_core_writer", "delete from core.event").await);
    denied(
        as_role(
            &cl,
            "jarvis_core_writer",
            "select * from security.audit_log",
        )
        .await,
    );

    // Security owner: policy and append-only audit; nothing in core.*, no audit rewrite.
    as_role(&cl, "jarvis_security_writer",
        "insert into security.rule (principal_id, action, effect, revision, created_at) values ('p1','a','allow',1,now())").await.unwrap();
    denied(
        as_role(
            &cl,
            "jarvis_security_writer",
            "update core.aggregate set revision = 99",
        )
        .await,
    );
    denied(as_role(&cl, "jarvis_security_writer", "select * from core.event").await);
    denied(
        as_role(
            &cl,
            "jarvis_security_writer",
            "update security.audit_log set outcome = 'x'",
        )
        .await,
    );
    denied(
        as_role(
            &cl,
            "jarvis_security_writer",
            "delete from security.audit_log",
        )
        .await,
    );
    denied(as_role(&cl, "jarvis_security_writer", "delete from security.rule").await);
}

// ---- REQ-PRV-001: encryption at rest ----------------------------------------------------------

fn cipher_with(ring: jarvis_crypto::Keyring) -> Arc<jarvis_crypto::Cipher> {
    Arc::new(jarvis_crypto::Cipher::new(ring))
}

const CANARY: &[u8] = b"CANARY-4f7a9c1e-do-not-leak";

#[tokio::test(flavor = "multi_thread")]
async fn payloads_are_encrypted_at_rest_and_decrypted_on_read() {
    let cl = Cluster::start();
    let ring = jarvis_crypto::Keyring::generate(1).unwrap();
    let store = Store::connect(&cl.config(), 4)
        .unwrap()
        .with_cipher(cipher_with(ring));
    store.migrate().await.unwrap();
    store
        .execute(&cmd(C1, AGG, 0, CANARY), &Fixed(now()))
        .await
        .unwrap();
    let c = raw(&cl).await;
    let stored: Vec<u8> = c
        .query_one("select payload from core.event", &[])
        .await
        .unwrap()
        .get(0);
    assert!(
        !stored.windows(CANARY.len()).any(|w| w == CANARY),
        "plaintext found at rest"
    );
    assert_eq!(stored[0], 1, "versioned envelope");
    let evs = store.read_events_after(0, 10).await.unwrap();
    assert_eq!(evs[0].payload, CANARY);
    let claimed = store
        .claim_outbox(10, time::Duration::seconds(30), now())
        .await
        .unwrap();
    assert_eq!(claimed[0].payload, CANARY);
    // A whole-database text dump contains no plaintext either.
    let out = std::process::Command::new(cl.bin().join("pg_dump"))
        .args(["-h", cl.dir().to_str().unwrap(), "-U", "jarvis", "postgres"])
        .env("LC_ALL", "en_US.UTF-8")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(
        !out.stdout.windows(CANARY.len()).any(|w| w == CANARY),
        "plaintext found in dump"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn tampered_swapped_or_wrong_key_ciphertext_is_rejected() {
    let cl = Cluster::start();
    let ring = jarvis_crypto::Keyring::generate(1).unwrap();
    let store = Store::connect(&cl.config(), 4)
        .unwrap()
        .with_cipher(cipher_with(ring));
    store.migrate().await.unwrap();
    store
        .execute(&cmd(C1, &aid(1), 0, b"first"), &Fixed(now()))
        .await
        .unwrap();
    store
        .execute(&cmd(C2, &aid(2), 0, b"second"), &Fixed(now()))
        .await
        .unwrap();
    assert_eq!(store.read_events_after(0, 10).await.unwrap().len(), 2);
    let c = raw(&cl).await;

    // Wrong key: a store with a different keyring cannot read anything.
    let stranger = Store::connect(&cl.config(), 2)
        .unwrap()
        .with_cipher(cipher_with(jarvis_crypto::Keyring::generate(1).unwrap()));
    assert!(stranger.read_events_after(0, 10).await.is_err());

    // Swap two ciphertexts between rows: bound to event/aggregate/sequence, so both fail.
    c.batch_execute(
        "update core.event set payload = case global_seq
             when 1 then (select payload from core.event where global_seq = 2)
             else (select payload from core.event where global_seq = 1) end",
    )
    .await
    .unwrap();
    assert!(
        store.read_events_after(0, 10).await.is_err(),
        "swapped ciphertext accepted"
    );

    // Bit flip in the stored envelope.
    c.batch_execute("update core.event set payload = set_byte(payload, 40, get_byte(payload, 40) # 1) where global_seq = 1")
        .await
        .unwrap();
    assert!(
        store.read_events_after(0, 1).await.is_err(),
        "tampered ciphertext accepted"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn key_rotation_keeps_history_readable_and_new_writes_use_the_new_key() {
    let cl = Cluster::start();
    let mut ring = jarvis_crypto::Keyring::generate(1).unwrap();
    let s1 = Store::connect(&cl.config(), 4)
        .unwrap()
        .with_cipher(cipher_with(ring.clone()));
    s1.migrate().await.unwrap();
    s1.execute(&cmd(C1, AGG, 0, b"before"), &Fixed(now()))
        .await
        .unwrap();
    ring.rotate().unwrap();
    let s2 = Store::connect(&cl.config(), 4)
        .unwrap()
        .with_cipher(cipher_with(ring.clone()));
    s2.execute(&cmd(C2, AGG, 0, b"after"), &Fixed(now()))
        .await
        .unwrap();
    let evs = s2.read_events_after(0, 10).await.unwrap();
    assert_eq!(
        evs.iter().map(|e| e.payload.clone()).collect::<Vec<_>>(),
        vec![b"before".to_vec(), b"after".to_vec()]
    );
    let c = raw(&cl).await;
    let ids: Vec<i32> = c
        .query(
            "select get_byte(payload, 4) from core.event order by global_seq",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    assert_eq!(ids, vec![1, 2], "old row under key 1, new row under key 2");
    // After retiring key 1 without re-wrapping, the old row is unreadable (so retire only after rewrap).
    let mut only_new = ring.clone();
    assert!(only_new.retire(1));
    let s3 = Store::connect(&cl.config(), 2)
        .unwrap()
        .with_cipher(cipher_with(only_new));
    assert!(s3.read_events_after(0, 10).await.is_err());
}
