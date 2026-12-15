//! REQ-ARC-005 / REQ-SEC-002 with REAL worker processes: killing a worker cannot crash the Core or
//! duplicate an external effect, and a worker can reach nothing but `WorkerService`.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use jarvis_contracts::v1::{
    ClaimTaskRequest, ControlRequest, ReadyRequest, control_service_client::ControlServiceClient,
    core_service_client::CoreServiceClient, health_service_client::HealthServiceClient,
    worker_service_client::WorkerServiceClient,
};
use jarvis_core::Daemon;
use jarvis_domain::{Clock, Effect};
use jarvis_store::{Observation, PrincipalKind, Store};
use jarvis_testkit::Cluster;
use jarvis_worker::{connect, observe_append};
use time::OffsetDateTime;
use uuid::Uuid;

struct Real;
impl Clock for Real {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

struct Env {
    cl: Cluster,
    store: Store,
    main_sock: PathBuf,
    worker_sock: PathBuf,
    out: PathBuf,
    _tmp: tempfile::TempDir,
    daemon: Arc<Daemon>,
}

async fn boot() -> Env {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 8).unwrap();
    // A 3 s Core lease renews and reconciles expired worker leases every second.
    let daemon = Daemon::with_lease_ttl(
        store.clone(),
        Arc::new(Real),
        None,
        time::Duration::seconds(3),
    );
    daemon.start().await.unwrap();
    let main_sock = cl.dir().join("core.sock");
    let worker_sock = cl.dir().join("worker.sock");
    let (d1, s1) = (daemon.clone(), main_sock.clone());
    tokio::spawn(async move { d1.serve(&s1, std::future::pending::<()>()).await.unwrap() });
    let (d2, s2) = (daemon.clone(), worker_sock.clone());
    tokio::spawn(async move {
        d2.serve_workers(&s2, std::future::pending::<()>())
            .await
            .unwrap()
    });
    for _ in 0..100 {
        if main_sock.exists() && worker_sock.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let now = OffsetDateTime::now_utc();
    store
        .register_principal("worker-1", PrincipalKind::Service, now)
        .await
        .unwrap();
    store
        .add_rule("worker-1", "worker.execute", Effect::Allow, now)
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("effects.txt");
    Env {
        cl,
        store,
        main_sock,
        worker_sock,
        out,
        _tmp: tmp,
        daemon,
    }
}

fn spawn_worker(e: &Env, id: &str, idle_ms: u64) -> Child {
    Command::new(env!("CARGO_BIN_EXE_jarvis-worker"))
        .args(["--socket"])
        .arg(&e.worker_sock)
        .args([
            "--principal",
            "worker-1",
            "--worker-id",
            id,
            "--lease-secs",
            "2",
        ])
        .args(["--idle-exit-ms", &idle_ms.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

async fn add(e: &Env, stall_before: u64, stall_after: u64) -> (Uuid, Uuid) {
    let run = e
        .store
        .create_run("worker-1", OffsetDateTime::now_utc())
        .await
        .unwrap();
    let params = format!("{}\nline-1\n{stall_before}\n{stall_after}", e.out.display());
    let task = e
        .store
        .add_task_with_params(run, "fs.append_line", &params, 3, OffsetDateTime::now_utc())
        .await
        .unwrap();
    (run, task)
}

async fn state(e: &Env, t: Uuid) -> String {
    e.store.task_info(t).await.unwrap().unwrap().state
}

async fn wait_state(e: &Env, t: Uuid, want: &str, secs: u64) {
    for _ in 0..secs * 20 {
        if state(e, t).await == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("task never reached {want}; is {}", state(e, t).await);
}

fn lines(p: &Path) -> usize {
    std::fs::read_to_string(p).map_or(0, |s| s.lines().count())
}

async fn core_is_healthy(e: &Env) {
    let ch = connect(&e.main_sock).await.unwrap();
    assert!(
        HealthServiceClient::new(ch)
            .ready(ReadyRequest {})
            .await
            .unwrap()
            .into_inner()
            .ready
    );
    assert_eq!(
        e.daemon.status().phase,
        jarvis_contracts::v1::RuntimePhase::Ready
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_process_completes_a_task_and_the_effect_happens_once() {
    let e = boot().await;
    let (run, task) = add(&e, 0, 0).await;
    let mut w = spawn_worker(&e, "w1", 600);
    wait_state(&e, task, "SUCCEEDED", 15).await;
    assert!(w.wait().unwrap().success());
    assert_eq!(lines(&e.out), 1);
    assert_eq!(e.store.run_state(run).await.unwrap().unwrap(), "SUCCEEDED");
}

#[tokio::test(flavor = "multi_thread")]
async fn killing_a_worker_before_the_effect_leaves_the_core_up_and_a_retry_performs_it_once() {
    let e = boot().await;
    let (_run, task) = add(&e, 30_000, 0).await;
    let mut w = spawn_worker(&e, "w1", 600);
    wait_state(&e, task, "RUNNING", 15).await; // intent journaled, effect not yet performed
    w.kill().unwrap();
    w.wait().unwrap();
    core_is_healthy(&e).await;
    // The lease lapses; the Core reconciles by itself and refuses to guess.
    wait_state(&e, task, "UNKNOWN_EFFECT", 15).await;
    assert_eq!(lines(&e.out), 0);
    assert!(
        e.store
            .claim_task("w2", time::Duration::seconds(5), OffsetDateTime::now_utc())
            .await
            .unwrap()
            .is_none()
    );
    // Operator observation: the line is not there, so the effect did not happen.
    assert!(!observe_append(&e.out, "line-1"));
    e.store
        .resolve_effect(
            task,
            "append-line",
            Observation::Absent,
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    // The fault-injection stall would apply again: drop it before the retry.
    set_fast_params(&e, task).await;
    let mut w2 = spawn_worker(&e, "w2", 600);
    wait_state(&e, task, "SUCCEEDED", 15).await;
    w2.wait().unwrap();
    assert_eq!(lines(&e.out), 1);
}

async fn set_fast_params(e: &Env, task: Uuid) {
    let (c, conn) = e.cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let p = format!("{}\nline-1\n0\n0", e.out.display());
    c.execute(
        "update execution.task set params = $2 where task_id = $1",
        &[&task, &p],
    )
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn killing_a_worker_after_the_effect_never_repeats_it() {
    let e = boot().await;
    let (_run, task) = add(&e, 0, 30_000).await;
    let mut w = spawn_worker(&e, "w1", 600);
    for _ in 0..200 {
        if lines(&e.out) == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        lines(&e.out),
        1,
        "effect performed, confirmation still pending"
    );
    w.kill().unwrap();
    w.wait().unwrap();
    core_is_healthy(&e).await;
    wait_state(&e, task, "UNKNOWN_EFFECT", 15).await;
    // Observation shows the line exists: the effect happened, so it must be skipped, not repeated.
    assert!(observe_append(&e.out, "line-1"));
    e.store
        .resolve_effect(
            task,
            "append-line",
            Observation::Confirmed,
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    set_fast_params(&e, task).await;
    let mut w2 = spawn_worker(&e, "w2", 600);
    wait_state(&e, task, "SUCCEEDED", 15).await;
    w2.wait().unwrap();
    assert_eq!(lines(&e.out), 1, "the effect was not duplicated");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_can_reach_only_the_worker_service_and_only_with_a_grant() {
    let e = boot().await;
    let ch = connect(&e.worker_sock).await.unwrap();
    // No Control, no Execute, no Health on the worker socket: it cannot change policy or controls.
    let r = ControlServiceClient::new(ch.clone())
        .apply(ControlRequest::default())
        .await
        .unwrap_err();
    assert_eq!(r.code(), tonic::Code::Unimplemented);
    let r = CoreServiceClient::new(ch.clone())
        .execute(jarvis_contracts::v1::CommandEnvelope::default())
        .await
        .unwrap_err();
    assert_eq!(r.code(), tonic::Code::Unimplemented);
    // An ungranted, an unknown and a revoked principal cannot claim anything.
    e.store
        .register_principal("rogue", PrincipalKind::Service, OffsetDateTime::now_utc())
        .await
        .unwrap();
    let (_run, task) = add(&e, 0, 0).await;
    let mut w = WorkerServiceClient::new(ch);
    for who in ["rogue", "ghost"] {
        let r = w
            .claim_task(ClaimTaskRequest {
                principal_id: who.into(),
                worker_id: "x".into(),
                lease_seconds: 5,
            })
            .await
            .unwrap_err();
        assert_eq!(r.code(), tonic::Code::PermissionDenied);
    }
    e.store
        .revoke_principal("worker-1", OffsetDateTime::now_utc())
        .await
        .unwrap();
    let r = w
        .claim_task(ClaimTaskRequest {
            principal_id: "worker-1".into(),
            worker_id: "x".into(),
            lease_seconds: 5,
        })
        .await
        .unwrap_err();
    assert_eq!(r.code(), tonic::Code::PermissionDenied);
    assert_eq!(state(&e, task).await, "READY");
    // Out-of-range leases are rejected.
    e.store
        .register_principal("w3", PrincipalKind::Service, OffsetDateTime::now_utc())
        .await
        .unwrap();
    e.store
        .add_rule(
            "w3",
            "worker.execute",
            Effect::Allow,
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    let r = w
        .claim_task(ClaimTaskRequest {
            principal_id: "w3".into(),
            worker_id: "x".into(),
            lease_seconds: 100_000,
        })
        .await
        .unwrap_err();
    assert_eq!(r.code(), tonic::Code::InvalidArgument);
}
