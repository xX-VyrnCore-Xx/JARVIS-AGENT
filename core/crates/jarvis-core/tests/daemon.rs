//! End-to-end tests: real daemon, real gRPC over a Unix socket, real PostgreSQL (no mocks).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    CommandEnvelope, CommandResult, DependencyState, ErrorClass, LiveRequest, ReadyRequest,
    RuntimePhase, command_result::Outcome, core_service_client::CoreServiceClient,
    health_service_client::HealthServiceClient,
};
use jarvis_core::Daemon;
use jarvis_domain::{Clock, Effect};
use jarvis_store::{PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
use tokio::net::UnixStream;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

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

struct Env {
    cl: Cluster,
    daemon: Arc<Daemon>,
    store: Store,
    sock: PathBuf,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

async fn boot(peer_uid: Option<u32>) -> Env {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 8).unwrap();
    let daemon = Daemon::new(store.clone(), Arc::new(Fixed(now())), peer_uid);
    daemon.start().await.unwrap();
    let sock = cl.dir().join("core.sock");
    let (stop, rx) = tokio::sync::oneshot::channel::<()>();
    let (d, s) = (daemon.clone(), sock.clone());
    let task = tokio::spawn(async move {
        d.serve(&s, async {
            let _ = rx.await;
        })
        .await
        .unwrap();
    });
    for _ in 0..100 {
        if sock.exists() && UnixStream::connect(&sock).await.is_ok() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    Env {
        cl,
        daemon,
        store,
        sock,
        stop,
        task,
    }
}

async fn channel(sock: &Path) -> Channel {
    let p = sock.to_path_buf();
    Endpoint::try_from("http://[::]:50051")
        .unwrap()
        .connect_with_connector(service_fn(move |_| {
            let p = p.clone();
            async move { Ok::<_, std::io::Error>(TokioIo::new(UnixStream::connect(p).await?)) }
        }))
        .await
        .unwrap()
}

const AGG: &str = "c1d2e3f4-0a1b-4c2d-8e3f-4a5b6c7d8e04";
const ACT: &str = "test.append";

fn cmd(id: &str, principal: &str, action: &str) -> CommandEnvelope {
    CommandEnvelope {
        command_id: id.into(),
        principal_id: principal.into(),
        correlation_id: "5d1c6a8e-9a53-4f56-8f0f-1e8a9a3f2b02".into(),
        schema_version: 1,
        expected_revision: 0,
        deadline: Some(prost_types::Timestamp {
            seconds: now().unix_timestamp() + 30,
            nanos: 0,
        }),
        command_type: action.into(),
        payload: b"x".to_vec(),
        aggregate_id: AGG.into(),
    }
}

fn id(n: u32) -> String {
    format!("0b6f7e0e-2f55-4c40-9d1f-6f1f3a1a{n:04x}")
}

fn error_of(r: &CommandResult) -> (ErrorClass, &str) {
    match r.outcome.as_ref().unwrap() {
        Outcome::Error(e) => (
            ErrorClass::try_from(e.error_class).unwrap(),
            e.code.as_str(),
        ),
        Outcome::Payload(_) => panic!("expected error, got success"),
    }
}

async fn events(cl: &Cluster) -> i64 {
    let (c, conn) = cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    c.query_one("select count(*) from core.event", &[])
        .await
        .unwrap()
        .get(0)
}

async fn shutdown(e: Env) {
    let _ = e.stop.send(());
    e.task.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn health_reports_real_state_and_degrades_with_the_database() {
    let e = boot(None).await;
    let ch = channel(&e.sock).await;
    let mut h = HealthServiceClient::new(ch);
    let live = h.live(LiveRequest {}).await.unwrap().into_inner();
    assert_eq!(live.phase, RuntimePhase::Ready as i32);
    let ready = h.ready(ReadyRequest {}).await.unwrap().into_inner();
    assert!(ready.ready);
    assert_eq!(ready.dependencies[0].state, DependencyState::Healthy as i32);

    e.cl.stop();
    let ready = h.ready(ReadyRequest {}).await.unwrap().into_inner();
    assert!(
        !ready.ready,
        "readiness must fail when the database is down"
    );
    assert_eq!(ready.dependencies[0].state, DependencyState::Failed as i32);
    // Liveness still answers (REQ-RUN-002: failed dependency does not kill the process).
    assert_eq!(
        h.live(LiveRequest {}).await.unwrap().into_inner().phase,
        RuntimePhase::Ready as i32
    );
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn socket_is_owner_only_and_removed_on_shutdown() {
    let e = boot(None).await;
    let meta = std::fs::metadata(&e.sock).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    let sock = e.sock.clone();
    let phase = e.daemon.clone();
    shutdown(e).await;
    assert!(!sock.exists());
    assert_eq!(phase.status().phase, RuntimePhase::Stopped);
    let _ = meta.uid();
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_or_unauthorized_principals_are_denied_before_any_side_effect() {
    let e = boot(None).await;
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    // Unknown principal.
    let r = c
        .execute(cmd(&id(1), "ghost", ACT))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        error_of(&r),
        (ErrorClass::PermissionDenied, "policy.denied")
    );
    // Registered, no rule: default deny.
    e.store
        .register_principal("dev1", PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    let r = c
        .execute(cmd(&id(2), "dev1", ACT))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        error_of(&r),
        (ErrorClass::PermissionDenied, "policy.denied")
    );
    assert_eq!(events(&e.cl).await, 0);
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn allowed_command_applies_once_replays_and_revocation_takes_effect_immediately() {
    let e = boot(None).await;
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    e.store
        .register_principal("dev1", PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    e.store
        .add_rule("dev1", ACT, Effect::Allow, now())
        .await
        .unwrap();

    let r1 = c
        .execute(cmd(&id(1), "dev1", ACT))
        .await
        .unwrap()
        .into_inner();
    assert!(matches!(r1.outcome, Some(Outcome::Payload(_))));
    assert_eq!(r1.new_revision, 1);
    let again = c
        .execute(cmd(&id(1), "dev1", ACT))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(again.new_revision, 1);
    assert_eq!(events(&e.cl).await, 1, "replay must not apply twice");
    // A different, un-granted action stays denied.
    let r = c
        .execute(cmd(&id(3), "dev1", "other.action"))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        error_of(&r),
        (ErrorClass::PermissionDenied, "policy.denied")
    );

    e.store.revoke_principal("dev1", now()).await.unwrap();
    let r = c
        .execute(cmd(&id(4), "dev1", ACT))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        error_of(&r),
        (ErrorClass::PermissionDenied, "policy.denied")
    );
    assert_eq!(events(&e.cl).await, 1);
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn policy_unavailable_fails_closed() {
    let e = boot(None).await;
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    e.store
        .register_principal("dev1", PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    e.store
        .add_rule("dev1", ACT, Effect::Allow, now())
        .await
        .unwrap();
    e.cl.stop();
    let r = c
        .execute(cmd(&id(1), "dev1", ACT))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        error_of(&r),
        (ErrorClass::Unavailable, "policy.unavailable")
    );
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_ready_phase_accepts_work_and_invalid_envelopes_are_typed_errors() {
    let e = boot(None).await;
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    e.store
        .register_principal("dev1", PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    e.store
        .add_rule("dev1", ACT, Effect::Allow, now())
        .await
        .unwrap();

    let mut bad = cmd(&id(1), "dev1", ACT);
    bad.command_id = "nope".into();
    assert_eq!(
        error_of(&c.execute(bad).await.unwrap().into_inner()),
        (ErrorClass::InvalidArgument, "command.invalid_command_id")
    );

    e.daemon.transition(RuntimePhase::SafeMode).unwrap();
    let r = c
        .execute(cmd(&id(2), "dev1", ACT))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(error_of(&r), (ErrorClass::Unavailable, "runtime.not_ready"));
    let mut h = HealthServiceClient::new(channel(&e.sock).await);
    assert!(!h.ready(ReadyRequest {}).await.unwrap().into_inner().ready);
    assert!(
        e.daemon.transition(RuntimePhase::Stopped).is_err(),
        "SAFE_MODE cannot jump to STOPPED"
    );

    e.daemon.transition(RuntimePhase::Ready).unwrap();
    let ok = c
        .execute(cmd(&id(2), "dev1", ACT))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(ok.new_revision, 1);
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn peer_with_a_foreign_uid_is_unauthenticated() {
    let own = std::fs::metadata("/tmp").map(|m| m.uid()).unwrap_or(0);
    // Expect a uid that is certainly not ours.
    let me = {
        let t = tempfile::tempdir().unwrap();
        std::fs::metadata(t.path()).unwrap().uid()
    };
    let _ = own;
    let e = boot(Some(me.wrapping_add(1))).await;
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    let err = c.execute(cmd(&id(1), "dev1", ACT)).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::Unauthenticated);
    let mut h = HealthServiceClient::new(channel(&e.sock).await);
    assert_eq!(
        h.live(LiveRequest {}).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn second_core_on_the_same_database_is_refused_until_the_first_releases() {
    let e = boot(None).await;
    let other = Daemon::new(e.store.clone(), Arc::new(Fixed(now())), None);
    match other.start().await {
        Err(jarvis_core::ServeError::Store(jarvis_store::StoreError::Rejected(d))) => {
            assert_eq!(d.code, "runtime.lease_held");
        }
        r => panic!("expected lease_held, got {r:?}"),
    }
    assert_eq!(other.status().phase, RuntimePhase::Initializing);
    let store = e.store.clone();
    let _ = e.stop.send(());
    e.task.await.unwrap();
    // The graceful shutdown released the lease, so a new instance may start.
    let next = Daemon::new(store, Arc::new(Fixed(now())), None);
    next.start().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn every_decision_is_audited_without_payloads_and_the_chain_verifies() {
    let e = boot(None).await;
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    e.store
        .register_principal("dev1", PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    e.store
        .add_rule("dev1", ACT, Effect::Allow, now())
        .await
        .unwrap();
    c.execute(cmd(&id(1), "dev1", ACT)).await.unwrap();
    c.execute(cmd(&id(2), "dev1", "other.action"))
        .await
        .unwrap();
    c.execute(cmd(&id(3), "ghost", ACT)).await.unwrap();
    let (db, conn) = e.cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let rows = db
        .query("select actor, subject, outcome from security.audit_log where action = 'authz.decision' order by seq", &[])
        .await
        .unwrap();
    let got: Vec<(String, String, String)> = rows
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect();
    assert_eq!(
        got,
        vec![
            ("dev1".into(), ACT.into(), "allow".into()),
            ("dev1".into(), "other.action".into(), "deny_default".into()),
            ("ghost".into(), ACT.into(), "deny_principal".into()),
        ]
    );
    assert_eq!(e.store.verify_audit(None).await.unwrap().records, 2 + 3);
    shutdown(e).await;
}

// ---- REQ-COM-004: event streams -------------------------------------------------------------

use jarvis_contracts::v1::{
    SubscribeRequest, SubscribeResponse, event_service_client::EventServiceClient,
    subscribe_response::Item,
};
use std::time::Duration;

async fn grant_stream(e: &Env) {
    e.store
        .register_principal("dev1", PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    e.store
        .add_rule("dev1", ACT, Effect::Allow, now())
        .await
        .unwrap();
    e.store
        .add_rule("dev1", "events.subscribe", Effect::Allow, now())
        .await
        .unwrap();
}

fn sub(after: u64) -> SubscribeRequest {
    SubscribeRequest {
        principal_id: "dev1".into(),
        after_cursor: after,
    }
}

async fn next(s: &mut tonic::Streaming<SubscribeResponse>) -> Item {
    tokio::time::timeout(Duration::from_secs(5), s.message())
        .await
        .expect("stream stalled")
        .unwrap()
        .expect("stream ended")
        .item
        .unwrap()
}

fn cursor_of(i: Item) -> u64 {
    match i {
        Item::Event(e) => e.cursor,
        Item::Resync(_) => panic!("unexpected resync"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stream_replays_tails_live_and_resumes_from_a_cursor() {
    let e = boot(None).await;
    grant_stream(&e).await;
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    for n in 1..=3 {
        c.execute(cmd(&id(n), "dev1", ACT)).await.unwrap();
    }
    let mut ev = EventServiceClient::new(channel(&e.sock).await);
    let mut s = ev.subscribe(sub(0)).await.unwrap().into_inner();
    for want in 1..=3 {
        assert_eq!(cursor_of(next(&mut s).await), want);
    }
    // Live tail: committed after the subscription started.
    c.execute(cmd(&id(4), "dev1", ACT)).await.unwrap();
    match next(&mut s).await {
        Item::Event(x) => {
            assert_eq!(x.cursor, 4);
            let env = x.event.unwrap();
            assert_eq!(env.event_type, ACT);
            assert_eq!(env.payload, b"x");
        }
        Item::Resync(_) => panic!("unexpected resync"),
    }
    drop(s);
    // Resume strictly after cursor 2: no duplicates, no loss.
    let mut s = ev.subscribe(sub(2)).await.unwrap().into_inner();
    assert_eq!(cursor_of(next(&mut s).await), 3);
    assert_eq!(cursor_of(next(&mut s).await), 4);
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stream_requires_authorization_and_leaks_no_events() {
    let e = boot(None).await;
    e.store
        .register_principal("dev1", PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    e.store
        .add_rule("dev1", ACT, Effect::Allow, now())
        .await
        .unwrap();
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    c.execute(cmd(&id(1), "dev1", ACT)).await.unwrap();
    let mut ev = EventServiceClient::new(channel(&e.sock).await);
    // Registered but not allowed to subscribe: default deny.
    let err = ev.subscribe(sub(0)).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::PermissionDenied);
    // Unknown principal and empty principal.
    let ghost = SubscribeRequest {
        principal_id: "ghost".into(),
        after_cursor: 0,
    };
    assert_eq!(
        ev.subscribe(ghost).await.unwrap_err().code(),
        tonic::Code::PermissionDenied
    );
    let empty = SubscribeRequest {
        principal_id: String::new(),
        after_cursor: 0,
    };
    assert_eq!(
        ev.subscribe(empty).await.unwrap_err().code(),
        tonic::Code::InvalidArgument
    );
    // Denials were audited.
    let (db, conn) = e.cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let n: i64 = db
        .query_one("select count(*) from security.audit_log where subject = 'events.subscribe' and outcome like 'deny%'", &[])
        .await.unwrap().get(0);
    assert_eq!(n, 2);
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn expired_or_impossible_cursors_trigger_resync() {
    let e = boot(None).await;
    grant_stream(&e).await;
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    for n in 1..=5 {
        c.execute(cmd(&id(n), "dev1", ACT)).await.unwrap();
    }
    e.store.set_stream_floor(3).await.unwrap();
    let mut ev = EventServiceClient::new(channel(&e.sock).await);
    for bad in [1u64, 2, 99] {
        let mut s = ev.subscribe(sub(bad)).await.unwrap().into_inner();
        match next(&mut s).await {
            Item::Resync(r) => assert_eq!((r.floor_cursor, r.head_cursor), (3, 5)),
            Item::Event(_) => panic!("must resync for cursor {bad}"),
        }
        assert!(
            s.message().await.unwrap().is_none(),
            "stream ends after resync"
        );
    }
    // Cursor exactly at the floor is resumable.
    let mut s = ev.subscribe(sub(3)).await.unwrap().into_inner();
    assert_eq!(cursor_of(next(&mut s).await), 4);
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gap_in_the_log_is_never_skipped() {
    let e = boot(None).await;
    grant_stream(&e).await;
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    for n in 1..=5 {
        c.execute(cmd(&id(n), "dev1", ACT)).await.unwrap();
    }
    let (db, conn) = e.cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    // Simulate corruption/out-of-band deletion of cursor 3.
    db.batch_execute(
        "delete from core.outbox where event_id = (select event_id from core.event where global_seq = 3);
         delete from core.event where global_seq = 3",
    ).await.unwrap();
    let mut ev = EventServiceClient::new(channel(&e.sock).await);
    let mut s = ev.subscribe(sub(0)).await.unwrap().into_inner();
    assert_eq!(cursor_of(next(&mut s).await), 1);
    assert_eq!(cursor_of(next(&mut s).await), 2);
    assert!(
        matches!(next(&mut s).await, Item::Resync(_)),
        "gap must force snapshot resync"
    );
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_consumer_does_not_block_writers_and_loses_nothing() {
    let e = boot(None).await;
    grant_stream(&e).await;
    let mut ev = EventServiceClient::new(channel(&e.sock).await);
    // Subscribe and then do not read at all.
    let mut slow = ev.subscribe(sub(0)).await.unwrap().into_inner();
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    let started = std::time::Instant::now();
    const N: u32 = 400;
    for n in 1..=N {
        let mut m = cmd(&id(n), "dev1", ACT);
        m.payload = vec![7u8; 4096]; // large enough to fill transport buffers
        let r = c.execute(m).await.unwrap().into_inner();
        assert_eq!(r.new_revision, u64::from(n));
    }
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "writers must not wait for the slow reader"
    );
    // Now drain: everything arrives, in order, exactly once.
    for want in 1..=u64::from(N) {
        assert_eq!(cursor_of(next(&mut slow).await), want);
    }
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn graceful_shutdown_is_not_blocked_by_open_streams() {
    let e = boot(None).await;
    grant_stream(&e).await;
    let mut ev = EventServiceClient::new(channel(&e.sock).await);
    let mut s = ev.subscribe(sub(0)).await.unwrap().into_inner();
    let _ = e.stop.send(());
    tokio::time::timeout(Duration::from_secs(10), e.task)
        .await
        .expect("shutdown hung on an open stream")
        .unwrap();
    // The stream ends with an UNAVAILABLE status or EOF, never hangs.
    let end = tokio::time::timeout(Duration::from_secs(5), s.message())
        .await
        .expect("stream hung");
    assert!(end.is_err() || end.unwrap().is_none());
    drop(e.cl);
}

// ---- REQ-SEC-004 / REQ-INC-002: owner emergency controls -------------------------------------

use jarvis_contracts::v1::{
    Connectivity, ControlAction, ControlRequest, MetricsRequest,
    control_service_client::ControlServiceClient,
};

fn ctl(action: ControlAction) -> ControlRequest {
    ControlRequest {
        action: action as i32,
        principal_id: String::new(),
        reason: "test".into(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn suspend_and_safe_mode_stop_work_and_resume_restores_it() {
    let e = boot(None).await;
    grant_stream(&e).await;
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    let mut k = ControlServiceClient::new(channel(&e.sock).await);
    let mut h = HealthServiceClient::new(channel(&e.sock).await);

    c.execute(cmd(&id(1), "dev1", ACT)).await.unwrap();
    let mut ev = EventServiceClient::new(channel(&e.sock).await);
    let mut s = ev.subscribe(sub(0)).await.unwrap().into_inner();
    assert_eq!(cursor_of(next(&mut s).await), 1);

    let r = k
        .apply(ctl(ControlAction::Suspend))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(r.phase, RuntimePhase::Suspended as i32);
    let denied = c
        .execute(cmd(&id(2), "dev1", ACT))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        error_of(&denied),
        (ErrorClass::Unavailable, "runtime.not_ready")
    );
    assert_eq!(
        events(&e.cl).await,
        1,
        "suspended Core must not create effects"
    );
    assert_eq!(
        ev.subscribe(sub(0)).await.unwrap_err().code(),
        tonic::Code::Unavailable
    );
    // The open stream ends instead of staying silently attached.
    let end = tokio::time::timeout(Duration::from_secs(5), s.message())
        .await
        .expect("stream hung");
    assert!(end.is_err());
    // Health and controls stay available while suspended.
    assert!(!h.ready(ReadyRequest {}).await.unwrap().into_inner().ready);

    // Invalid transitions are typed errors, not silent no-ops.
    let err = k.apply(ctl(ControlAction::Suspend)).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::FailedPrecondition);
    k.apply(ctl(ControlAction::Resume)).await.unwrap();
    assert_eq!(
        c.execute(cmd(&id(2), "dev1", ACT))
            .await
            .unwrap()
            .into_inner()
            .new_revision,
        2
    );

    k.apply(ctl(ControlAction::SafeMode)).await.unwrap();
    let denied = c
        .execute(cmd(&id(3), "dev1", ACT))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        error_of(&denied),
        (ErrorClass::Unavailable, "runtime.not_ready")
    );
    k.apply(ctl(ControlAction::ExitSafeMode)).await.unwrap();
    assert!(h.ready(ReadyRequest {}).await.unwrap().into_inner().ready);
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn network_isolation_blocks_egress_and_restore_needs_ready() {
    let e = boot(None).await;
    let mut k = ControlServiceClient::new(channel(&e.sock).await);
    assert!(e.daemon.egress_allowed());
    let r = k
        .apply(ctl(ControlAction::IsolateNetwork))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(r.connectivity, Connectivity::Offline as i32);
    assert!(!e.daemon.egress_allowed());
    // Local work continues while isolated (local-first).
    e.store
        .register_principal("dev1", PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    e.store
        .add_rule("dev1", ACT, Effect::Allow, now())
        .await
        .unwrap();
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    assert_eq!(
        c.execute(cmd(&id(1), "dev1", ACT))
            .await
            .unwrap()
            .into_inner()
            .new_revision,
        1
    );
    // Cannot restore the network from a non-READY phase.
    k.apply(ctl(ControlAction::Suspend)).await.unwrap();
    assert_eq!(
        k.apply(ctl(ControlAction::RestoreNetwork))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::FailedPrecondition
    );
    k.apply(ctl(ControlAction::Resume)).await.unwrap();
    k.apply(ctl(ControlAction::RestoreNetwork)).await.unwrap();
    assert!(e.daemon.egress_allowed());
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn revoke_control_takes_effect_on_the_next_command_and_is_audited() {
    let e = boot(None).await;
    grant_stream(&e).await;
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    let mut k = ControlServiceClient::new(channel(&e.sock).await);
    assert_eq!(
        c.execute(cmd(&id(1), "dev1", ACT))
            .await
            .unwrap()
            .into_inner()
            .new_revision,
        1
    );
    let mut req = ctl(ControlAction::RevokePrincipal);
    assert_eq!(
        k.apply(req.clone()).await.unwrap_err().code(),
        tonic::Code::InvalidArgument
    );
    req.principal_id = "dev1".into();
    k.apply(req).await.unwrap();
    let r = c
        .execute(cmd(&id(2), "dev1", ACT))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        error_of(&r),
        (ErrorClass::PermissionDenied, "policy.denied")
    );
    assert!(e.store.verify_audit(None).await.unwrap().records > 0);
    let (db, conn) = e.cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let n: i64 = db
        .query_one("select count(*) from security.audit_log where action = 'control.applied' and outcome = 'revoke_principal'", &[])
        .await.unwrap().get(0);
    assert_eq!(n, 1);
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn emergency_stop_works_with_the_database_down() {
    let e = boot(None).await;
    let mut k = ControlServiceClient::new(channel(&e.sock).await);
    e.cl.stop(); // no database, no policy store, no audit
    // Suspend still works without the database...
    k.apply(ctl(ControlAction::Suspend)).await.unwrap();
    // ...and so does the emergency stop, which ends the serve loop.
    k.apply(ctl(ControlAction::EmergencyStop)).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), e.task)
        .await
        .expect("emergency stop did not terminate the Core")
        .unwrap();
    assert_eq!(e.daemon.status().phase, RuntimePhase::Stopped);
    assert!(!e.sock.exists());
    drop(e.cl);
}

#[tokio::test(flavor = "multi_thread")]
async fn controls_reject_foreign_peers_and_unspecified_actions() {
    let me = {
        let t = tempfile::tempdir().unwrap();
        std::fs::metadata(t.path()).unwrap().uid()
    };
    let e = boot(Some(me.wrapping_add(1))).await;
    let mut k = ControlServiceClient::new(channel(&e.sock).await);
    assert_eq!(
        k.apply(ctl(ControlAction::EmergencyStop))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unauthenticated
    );
    assert_eq!(
        k.metrics(MetricsRequest {}).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    assert_eq!(
        e.daemon.status().phase,
        RuntimePhase::Ready,
        "a foreign peer must not stop the Core"
    );
    shutdown(e).await;

    let e = boot(None).await;
    let mut k = ControlServiceClient::new(channel(&e.sock).await);
    assert_eq!(
        k.apply(ctl(ControlAction::Unspecified))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::InvalidArgument
    );
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn metrics_count_outcomes_without_identifiers() {
    let e = boot(None).await;
    grant_stream(&e).await;
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    let mut k = ControlServiceClient::new(channel(&e.sock).await);
    c.execute(cmd(&id(1), "dev1", ACT)).await.unwrap();
    c.execute(cmd(&id(2), "dev1", "nope.action")).await.unwrap();
    let mut bad = cmd(&id(3), "dev1", ACT);
    bad.command_id = "x".into();
    c.execute(bad).await.unwrap();
    k.apply(ctl(ControlAction::IsolateNetwork)).await.unwrap();
    let m = k
        .metrics(MetricsRequest {})
        .await
        .unwrap()
        .into_inner()
        .counters;
    assert_eq!(m.get("commands.applied"), Some(&1));
    assert_eq!(m.get("commands.denied"), Some(&1));
    assert_eq!(m.get("commands.rejected"), Some(&1));
    assert_eq!(m.get("controls.applied"), Some(&1));
    assert!(m.keys().all(|k| {
        k.chars()
            .all(|c| c.is_ascii_lowercase() || c == '.' || c == '_')
    }));
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn suspension_and_emergency_stop_stop_new_dispatch_and_cancel_records_uncertainty() {
    let e = boot(None).await;
    e.store
        .register_principal("agent", PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    let run = e.store.create_run("agent", now()).await.unwrap();
    let t1 = e.store.add_task(run, "a", 3, now()).await.unwrap();
    e.store
        .add_task(run, "b", 3, now() + time::Duration::seconds(1))
        .await
        .unwrap();
    let ttl = time::Duration::seconds(30);

    let mut k = ControlServiceClient::new(channel(&e.sock).await);
    k.apply(ctl(ControlAction::Suspend)).await.unwrap();
    assert!(
        e.daemon.claim_task("w", ttl).await.unwrap().is_none(),
        "no dispatch while suspended"
    );
    k.apply(ctl(ControlAction::Resume)).await.unwrap();

    let c = e.daemon.claim_task("w", ttl).await.unwrap().unwrap();
    assert_eq!(c.task_id, t1);
    e.store
        .begin_effect(c.attempt_id, c.fencing_token, "call", now())
        .await
        .unwrap();
    // Owner kills the run: the in-flight effect is recorded as uncertain, nothing else dispatches.
    let rep = e.daemon.cancel_run(run).await.unwrap();
    assert_eq!((rep.unknown_effect_tasks, rep.cancelled), (1, 1));
    assert!(e.daemon.claim_task("w", ttl).await.unwrap().is_none());
    k.apply(ctl(ControlAction::EmergencyStop)).await.unwrap();
    assert!(e.daemon.claim_task("w", ttl).await.unwrap().is_none());
    assert_eq!(
        e.daemon
            .counters()
            .get("tasks.dispatch_refused")
            .copied()
            .unwrap_or(0),
        2
    );
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn snapshot_then_resume_recovers_missed_state_and_expired_cursors_resync_via_snapshot() {
    use jarvis_contracts::v1::{SnapshotRequest, subscribe_response::Item};
    let e = boot(None).await;
    grant_stream(&e).await;
    e.store
        .add_rule("dev1", "events.snapshot", Effect::Allow, now())
        .await
        .unwrap();
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    let mut ev = EventServiceClient::new(channel(&e.sock).await);
    for n in 1..=3 {
        c.execute(cmd(&id(n), "dev1", ACT)).await.unwrap();
    }
    let run = e.store.create_run("dev1", now()).await.unwrap();
    e.store.add_task(run, "t", 3, now()).await.unwrap();
    e.store
        .register_principal("other", PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    e.store.create_run("other", now()).await.unwrap();

    let snap = ev
        .snapshot(SnapshotRequest {
            principal_id: "dev1".into(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(snap.cursor, 3);
    assert_eq!(
        snap.runs.len(),
        1,
        "another principal's runs are not exposed"
    );
    assert_eq!(snap.runs[0].run_id, run.to_string());
    assert_eq!(snap.runs[0].tasks.len(), 1);
    assert!(snap.policy_revision > 0);

    // The client was away while two more events were committed; resuming at the snapshot cursor
    // delivers exactly the missed ones, in order.
    for n in 4..=5 {
        c.execute(cmd(&id(n), "dev1", ACT)).await.unwrap();
    }
    let mut s = ev.subscribe(sub(snap.cursor)).await.unwrap().into_inner();
    for want in [4, 5] {
        match next(&mut s).await {
            Item::Event(x) => assert_eq!(x.cursor, want),
            Item::Resync(_) => panic!("unexpected resync"),
        }
    }
    drop(s);

    // Retention moves the floor: the old cursor can no longer resume and a snapshot recovers.
    e.store.set_stream_floor(4).await.unwrap();
    let mut s = ev.subscribe(sub(1)).await.unwrap().into_inner();
    assert!(matches!(next(&mut s).await, Item::Resync(_)));
    let again = ev
        .snapshot(SnapshotRequest {
            principal_id: "dev1".into(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(again.cursor, 5);
    assert!(ev.subscribe(sub(again.cursor)).await.is_ok());

    // Without the grant the snapshot is denied and audited like any other decision.
    let denied = ev
        .snapshot(SnapshotRequest {
            principal_id: "other".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(denied.code(), tonic::Code::PermissionDenied);
    shutdown(e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn storage_failures_surface_as_typed_errors_without_internal_details() {
    let e = boot(None).await;
    grant_stream(&e).await;
    let mut c = CoreServiceClient::new(channel(&e.sock).await);
    let mut ev = EventServiceClient::new(channel(&e.sock).await);
    e.cl.stop();
    let r = c
        .execute(cmd(&id(1), "dev1", ACT))
        .await
        .unwrap()
        .into_inner();
    let Outcome::Error(err) = r.outcome.unwrap() else {
        panic!("expected error")
    };
    assert_eq!(
        ErrorClass::try_from(err.error_class).unwrap(),
        ErrorClass::Unavailable
    );
    let st = ev.subscribe(sub(0)).await.unwrap_err();
    assert_eq!(st.code(), tonic::Code::Unavailable);
    for text in [err.message.to_lowercase(), st.message().to_lowercase()] {
        for leak in [
            "postgres",
            "sql",
            "socket",
            "connection",
            "panicked",
            "stack",
            "/users",
            "deadpool",
            "tokio",
        ] {
            assert!(!text.contains(leak), "error text leaks `{leak}`: {text}");
        }
    }
    shutdown(e).await;
}

// ---- Safe mode must have a real, lasting reason, and must end by itself when the reason is gone -------------

struct RealClock;
impl Clock for RealClock {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

async fn serve_with_short_lease() -> (
    Cluster,
    Arc<Daemon>,
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<()>,
) {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 4).unwrap();
    // 3 s lease, renewed every second, on the real clock so that a lease can really lapse.
    let daemon =
        Daemon::with_lease_ttl(store, Arc::new(RealClock), None, time::Duration::seconds(3));
    daemon.start().await.unwrap();
    let sock = cl.dir().join("core.sock");
    let (stop, rx) = tokio::sync::oneshot::channel::<()>();
    let (d, s) = (daemon.clone(), sock);
    let task = tokio::spawn(async move {
        d.serve(&s, async {
            let _ = rx.await;
        })
        .await
        .unwrap();
    });
    (cl, daemon, stop, task)
}

async fn sql(cl: &Cluster, q: &str) {
    let (c, conn) = cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    c.batch_execute(q).await.unwrap();
}

async fn wait_phase(d: &Arc<Daemon>, want: RuntimePhase, secs: u64) -> bool {
    for _ in 0..secs * 10 {
        if d.status().phase == want {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    false
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lapsed_own_lease_after_sleep_is_taken_back_without_entering_safe_mode() {
    let (cl, d, stop, task) = serve_with_short_lease().await;
    // The Mac slept: the lease expired while nobody else took it.
    sql(
        &cl,
        "update core.core_lease set expires_at = now() - interval '1 minute' where singleton",
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(3500)).await;
    assert_eq!(
        d.status().phase,
        RuntimePhase::Ready,
        "no reason for SAFE_MODE"
    );
    let _ = stop.send(());
    task.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn another_core_taking_the_lease_means_safe_mode_and_it_ends_when_that_core_is_gone() {
    let (cl, d, stop, task) = serve_with_short_lease().await;
    sql(
        &cl,
        "update core.core_lease set holder = gen_random_uuid(), expires_at = now() + interval '2 seconds', epoch = epoch + 1 where singleton",
    )
    .await;
    assert!(
        wait_phase(&d, RuntimePhase::SafeMode, 4).await,
        "a real second holder must stop work"
    );
    // The other Core's lease runs out: this Core takes over again and leaves SAFE_MODE on its own.
    assert!(
        wait_phase(&d, RuntimePhase::Ready, 8).await,
        "SAFE_MODE must end by itself when the reason is gone"
    );
    let _ = stop.send(());
    task.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_safe_mode_requested_by_the_owner_is_never_undone_by_the_lease_loop() {
    let (_cl, d, stop, task) = serve_with_short_lease().await;
    d.transition(RuntimePhase::SafeMode).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(3500)).await;
    assert_eq!(d.status().phase, RuntimePhase::SafeMode);
    let _ = stop.send(());
    task.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn built_in_sub_agents_are_proposed_once_and_never_self_approved() {
    use jarvis_domain::agent::Registry;
    let e = boot(None).await;
    e.store
        .register_principal("owner", PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    let n = e.daemon.register_builtin_agents("owner").await.unwrap();
    assert_eq!(n, jarvis_domain::orchestrator::builtin_agents().len());
    assert_eq!(
        e.daemon.register_builtin_agents("owner").await.unwrap(),
        0,
        "idempotent"
    );
    for m in jarvis_domain::orchestrator::builtin_agents() {
        assert_eq!(
            e.store
                .agent_registry_state(&m.id, m.version)
                .await
                .unwrap(),
            Some(Registry::Proposed),
            "{} must wait for the owner",
            m.id
        );
    }
    // Only the owner can approve, and only the exact digest they reviewed.
    let scout = jarvis_domain::orchestrator::builtin_agents().remove(1);
    e.store
        .decide_agent("scout", 1, &scout.digest(), true, "owner", now())
        .await
        .unwrap();
    assert_eq!(
        e.store.agent_registry_state("scout", 1).await.unwrap(),
        Some(Registry::Approved)
    );
    shutdown(e).await;
}
