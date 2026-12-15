//! M01 exit evidence (ROADMAP): restart and negative-authorization integration test, run against the
//! real `jarvis-core` binary, a real PostgreSQL cluster and real gRPC over a Unix socket. The Core is
//! killed with SIGKILL (no cleanup), restarted, and must serve the same state.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    CommandEnvelope, ErrorClass, ReadyRequest, command_result::Outcome,
    core_service_client::CoreServiceClient, health_service_client::HealthServiceClient,
};
use jarvis_domain::Effect;
use jarvis_store::{PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
use tokio::net::UnixStream;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

const ACT: &str = "test.append";
const AGG: &str = "c1d2e3f4-0a1b-4c2d-8e3f-4a5b6c7d8e04";

fn spawn_core(cl: &Cluster, sock: &Path, keys: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
        .arg("--socket")
        .arg(sock)
        .arg("--pg-socket-dir")
        .arg(cl.dir())
        .args(["--pg-user", "jarvis", "--lease-ttl-secs", "3"])
        .arg("--key-file")
        .arg(keys)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

async fn connect(sock: &Path, within: Duration) -> Channel {
    let start = Instant::now();
    loop {
        let p = sock.to_path_buf();
        let attempt = Endpoint::try_from("http://[::]:50051")
            .unwrap()
            .connect_with_connector(service_fn(move |_| {
                let p = p.clone();
                async move { Ok::<_, std::io::Error>(TokioIo::new(UnixStream::connect(p).await?)) }
            }))
            .await;
        if let Ok(ch) = attempt {
            // Wait until READY: during recovery the socket may not exist yet.
            let mut h = HealthServiceClient::new(ch.clone());
            if h.ready(ReadyRequest {})
                .await
                .is_ok_and(|r| r.into_inner().ready)
            {
                return ch;
            }
        }
        assert!(
            start.elapsed() < within,
            "Core did not become ready in {within:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn cmd(id: &str, principal: &str, action: &str, expected: u64) -> CommandEnvelope {
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap();
    CommandEnvelope {
        command_id: id.into(),
        principal_id: principal.into(),
        correlation_id: "5d1c6a8e-9a53-4f56-8f0f-1e8a9a3f2b02".into(),
        schema_version: 1,
        expected_revision: expected,
        deadline: Some(prost_types::Timestamp {
            seconds: now + 60,
            nanos: 0,
        }),
        command_type: action.into(),
        payload: b"x".to_vec(),
        aggregate_id: AGG.into(),
    }
}

fn code(r: &jarvis_contracts::v1::CommandResult) -> (ErrorClass, String) {
    match r.outcome.as_ref().unwrap() {
        Outcome::Error(e) => (ErrorClass::try_from(e.error_class).unwrap(), e.code.clone()),
        Outcome::Payload(_) => panic!("expected an error outcome"),
    }
}

async fn scalar(cl: &Cluster, sql: &str) -> i64 {
    let (c, conn) = cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    c.query_one(sql, &[]).await.unwrap().get(0)
}

#[tokio::test(flavor = "multi_thread")]
async fn core_survives_sigkill_restart_and_stays_default_deny() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let init = Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
        .arg("init-keys")
        .arg(&keys)
        .status()
        .unwrap();
    assert!(init.success());
    let id = |n: u32| format!("0b6f7e0e-2f55-4c40-9d1f-6f1f3a1d{n:04x}");

    // Seed policy through the store (the only way to change policy today).
    let store = Store::connect(&cl.config(), 4).unwrap();
    store.migrate().await.unwrap();
    let t = OffsetDateTime::now_utc();
    store
        .register_principal("dev1", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    store.add_rule("dev1", ACT, Effect::Allow, t).await.unwrap();

    // 1. First life.
    let mut core = spawn_core(&cl, &sock, &keys);
    let ch = connect(&sock, Duration::from_secs(20)).await;
    let mut c = CoreServiceClient::new(ch);
    let first = c
        .execute(cmd(&id(1), "dev1", ACT, 0))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(first.new_revision, 1);
    // Negative authorization: unknown principal, registered-but-ungranted action.
    let r = c
        .execute(cmd(&id(2), "ghost", ACT, 0))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        code(&r),
        (ErrorClass::PermissionDenied, "policy.denied".into())
    );
    let r = c
        .execute(cmd(&id(3), "dev1", "other.action", 0))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        code(&r),
        (ErrorClass::PermissionDenied, "policy.denied".into())
    );
    assert_eq!(scalar(&cl, "select count(*) from core.event").await, 1);

    // 2. Crash: SIGKILL, no shutdown path, lease not released, socket file left behind.
    core.kill().unwrap();
    core.wait().unwrap();
    assert!(sock.exists(), "a killed Core leaves a stale socket");
    drop(c);

    // 3. Second life: waits out the dead instance's lease, removes the stale socket, recovers.
    let mut core = spawn_core(&cl, &sock, &keys);
    let ch = connect(&sock, Duration::from_secs(30)).await;
    let mut c = CoreServiceClient::new(ch);

    // Replay of the pre-crash command returns the recorded outcome and applies nothing.
    let replay = c
        .execute(cmd(&id(1), "dev1", ACT, 0))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(replay.new_revision, 1);
    assert_eq!(scalar(&cl, "select count(*) from core.event").await, 1);
    // State continues from the recovered revision; a stale revision is a recorded CONFLICT.
    let next = c
        .execute(cmd(&id(4), "dev1", ACT, 1))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(next.new_revision, 2);
    let stale = c
        .execute(cmd(&id(5), "dev1", ACT, 1))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        code(&stale),
        (ErrorClass::Conflict, "command.stale_revision".into())
    );
    // Authorization is still default-deny after the restart, and revocation survives it.
    let r = c
        .execute(cmd(&id(6), "ghost", ACT, 0))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        code(&r),
        (ErrorClass::PermissionDenied, "policy.denied".into())
    );
    store
        .revoke_principal("dev1", OffsetDateTime::now_utc())
        .await
        .unwrap();
    let r = c
        .execute(cmd(&id(7), "dev1", ACT, 0))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        code(&r),
        (ErrorClass::PermissionDenied, "policy.denied".into())
    );
    assert_eq!(scalar(&cl, "select count(*) from core.event").await, 2);
    // Audit chain intact across the crash.
    store.verify_audit(None).await.unwrap();

    // 4. Graceful stop: SIGTERM exits 0, removes the socket and releases the lease.
    let status = Command::new("kill")
        .args(["-TERM", &core.id().to_string()])
        .status()
        .unwrap();
    assert!(status.success());
    let start = Instant::now();
    let exit = loop {
        if let Some(s) = core.try_wait().unwrap() {
            break s;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "Core ignored SIGTERM"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(
        exit.success(),
        "graceful shutdown must exit 0, got {exit:?}"
    );
    assert!(!sock.exists());
    assert_eq!(
        scalar(
            &cl,
            "select count(*) from core.core_lease where holder is null"
        )
        .await,
        1
    );
}

/// AT-PRV-002 (logs and exports part): a secret canary sent through the real daemon must not appear
/// in the Core's stdout/stderr, the PostgreSQL server log, the stored column, or a full dump; an
/// authorized subscriber still receives it in plaintext. (Model requests: none exist yet.)
#[tokio::test(flavor = "multi_thread")]
async fn canary_payload_never_reaches_logs_or_storage_but_authorized_readers_get_it() {
    use jarvis_contracts::v1::{
        SubscribeRequest, event_service_client::EventServiceClient, subscribe_response::Item,
    };
    const CANARY: &[u8] = b"CANARY-9b1d3f7a-secret-do-not-log";
    let has = |hay: &[u8]| hay.windows(CANARY.len()).any(|w| w == CANARY);

    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    assert!(
        Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
            .arg("init-keys")
            .arg(&keys)
            .status()
            .unwrap()
            .success()
    );
    let store = Store::connect(&cl.config(), 4).unwrap();
    store.migrate().await.unwrap();
    let t = OffsetDateTime::now_utc();
    store
        .register_principal("dev1", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    store.add_rule("dev1", ACT, Effect::Allow, t).await.unwrap();
    store
        .add_rule("dev1", "events.subscribe", Effect::Allow, t)
        .await
        .unwrap();

    let out = cl.dir().join("core.out");
    let err = cl.dir().join("core.err");
    let mut core = Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
        .arg("--socket")
        .arg(&sock)
        .arg("--pg-socket-dir")
        .arg(cl.dir())
        .args(["--pg-user", "jarvis", "--lease-ttl-secs", "3", "--key-file"])
        .arg(&keys)
        .stdout(std::fs::File::create(&out).unwrap())
        .stderr(std::fs::File::create(&err).unwrap())
        .spawn()
        .unwrap();
    let ch = connect(&sock, Duration::from_secs(20)).await;
    let mut c = CoreServiceClient::new(ch.clone());
    let mut m = cmd("0b6f7e0e-2f55-4c40-9d1f-6f1f3a1e0001", "dev1", ACT, 0);
    m.payload = CANARY.to_vec();
    assert_eq!(c.execute(m).await.unwrap().into_inner().new_revision, 1);

    // Authorized subscriber receives the plaintext.
    let mut ev = EventServiceClient::new(ch);
    let mut s = ev
        .subscribe(SubscribeRequest {
            principal_id: "dev1".into(),
            after_cursor: 0,
        })
        .await
        .unwrap()
        .into_inner();
    match s.message().await.unwrap().unwrap().item.unwrap() {
        Item::Event(e) => assert_eq!(e.event.unwrap().payload, CANARY),
        Item::Resync(_) => panic!("unexpected resync"),
    }

    let dump = Command::new(cl.bin().join("pg_dump"))
        .args(["-h", cl.dir().to_str().unwrap(), "-U", "jarvis", "postgres"])
        .env("LC_ALL", "en_US.UTF-8")
        .output()
        .unwrap();
    assert!(dump.status.success());
    assert!(!has(&dump.stdout), "canary in database dump");

    core.kill().unwrap();
    core.wait().unwrap();
    for f in [out, err, cl.dir().join("log")] {
        let bytes = std::fs::read(&f).unwrap_or_default();
        assert!(!has(&bytes), "canary found in {}", f.display());
    }
}

/// REQ-RUN-004 / REQ-ARC-005 / REQ-CORE-004: the real Core is SIGKILLed while a worker holds a
/// lease with an external effect in flight. After restart the unfinished task is reconciled, the
/// effect is recorded as UNKNOWN and nothing is dispatched or repeated until it is resolved.
#[tokio::test(flavor = "multi_thread")]
async fn sigkill_with_an_effect_in_flight_is_reconciled_without_a_repeat() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    assert!(
        Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
            .arg("init-keys")
            .arg(&keys)
            .status()
            .unwrap()
            .success()
    );
    let store = Store::connect(&cl.config(), 4).unwrap();
    store.migrate().await.unwrap();
    let t = OffsetDateTime::now_utc();
    store
        .register_principal("dev1", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    let run = store.create_run("dev1", t).await.unwrap();
    let in_flight = store.add_task(run, "send", 3, t).await.unwrap();
    let idle = store
        .add_task(run, "other", 3, t + time::Duration::seconds(1))
        .await
        .unwrap();

    let mut core = spawn_core(&cl, &sock, &keys);
    let _ = connect(&sock, Duration::from_secs(20)).await;
    // A worker with a long lease claims both tasks and starts an effect on the first.
    let ttl = time::Duration::minutes(10);
    let a = store
        .claim_task("w1", ttl, OffsetDateTime::now_utc())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(a.task_id, in_flight);
    store
        .begin_effect(
            a.attempt_id,
            a.fencing_token,
            "mail-1",
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    let b = store
        .claim_task("w1", ttl, OffsetDateTime::now_utc())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(b.task_id, idle);

    core.kill().unwrap();
    core.wait().unwrap();
    // Leases are still nominally valid: only the restart reconciliation can revoke them.
    let mut core = spawn_core(&cl, &sock, &keys);
    let _ = connect(&sock, Duration::from_secs(30)).await;

    let st = |id| {
        let s = store.clone();
        async move { s.task_info(id).await.unwrap().unwrap().state }
    };
    assert_eq!(st(in_flight).await, "UNKNOWN_EFFECT");
    assert_eq!(st(idle).await, "RETRY_WAIT");
    assert_eq!(
        store.unknown_effects().await.unwrap(),
        vec![(in_flight, "mail-1".to_owned())]
    );
    // The killed worker's token is dead; the safe task is dispatchable, the uncertain one is not.
    let now = OffsetDateTime::now_utc();
    assert!(
        store
            .heartbeat(a.attempt_id, a.fencing_token, ttl, now)
            .await
            .is_err()
    );
    let c = store.claim_task("w2", ttl, now).await.unwrap().unwrap();
    assert_eq!(c.task_id, idle);
    assert!(store.claim_task("w2", ttl, now).await.unwrap().is_none());
    assert_eq!(
        scalar(
            &cl,
            "select count(*) from execution.effect where state = 'UNKNOWN'"
        )
        .await,
        1
    );
    core.kill().unwrap();
    core.wait().unwrap();
}
