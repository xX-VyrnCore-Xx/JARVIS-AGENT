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
