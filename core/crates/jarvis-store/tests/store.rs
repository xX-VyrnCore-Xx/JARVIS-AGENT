//! Integration tests against a REAL, throwaway PostgreSQL 17 cluster (no mocks).
//! Needs PostgreSQL server binaries: set JARVIS_PG_BIN or install postgresql@17.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use jarvis_contracts::v1::{CommandEnvelope, ErrorClass};
use jarvis_domain::Clock;
use jarvis_store::{CommandOutcome, Store, StoreError};
use prost_types as _;
use time::OffsetDateTime;
use tokio_postgres::{Config, NoTls};

struct Fixed(OffsetDateTime);
impl Clock for Fixed {
    fn now(&self) -> OffsetDateTime {
        self.0
    }
}

fn pg_bin() -> PathBuf {
    if let Ok(p) = std::env::var("JARVIS_PG_BIN") {
        return p.into();
    }
    for c in [
        "/opt/homebrew/opt/postgresql@17/bin",
        "/usr/lib/postgresql/17/bin",
    ] {
        if Path::new(c).join("initdb").exists() {
            return c.into();
        }
    }
    panic!("PostgreSQL binaries not found: install postgresql@17 or set JARVIS_PG_BIN");
}

struct Cluster {
    dir: tempfile::TempDir,
    bin: PathBuf,
}

impl Cluster {
    fn start() -> Self {
        let bin = pg_bin();
        let dir = tempfile::Builder::new()
            .prefix("jpg")
            .tempdir_in("/tmp")
            .unwrap();
        let data = dir.path().join("data");
        let run = |prog: &str, args: &[&str]| {
            let out = Command::new(bin.join(prog))
                .args(args)
                .env("LC_ALL", "en_US.UTF-8")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{prog} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run(
            "initdb",
            &[
                "-D",
                data.to_str().unwrap(),
                "-U",
                "jarvis",
                "--auth-local=trust",
                "--locale=C",
                "-E",
                "UTF8",
            ],
        );
        let opts = format!(
            "-c listen_addresses= -c unix_socket_directories={} -c fsync=off -c max_connections=50",
            dir.path().display()
        );
        run(
            "pg_ctl",
            &[
                "-D",
                data.to_str().unwrap(),
                "-o",
                &opts,
                "-w",
                "-l",
                dir.path().join("log").to_str().unwrap(),
                "start",
            ],
        );
        Self { dir, bin }
    }

    fn config(&self) -> Config {
        let mut c = Config::new();
        c.host_path(self.dir.path())
            .user("jarvis")
            .dbname("postgres");
        c
    }
}

impl Drop for Cluster {
    fn drop(&mut self) {
        let _ = Command::new(self.bin.join("pg_ctl"))
            .args([
                "-D",
                self.dir.path().join("data").to_str().unwrap(),
                "-m",
                "immediate",
                "-w",
                "stop",
            ])
            .output();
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
    let _ = Command::new(cl.bin.join("pg_ctl"))
        .args([
            "-D",
            cl.dir.path().join("data").to_str().unwrap(),
            "-m",
            "immediate",
            "-w",
            "stop",
        ])
        .output()
        .unwrap();
    assert!(
        store.ping().await.is_err(),
        "readiness must fail when the DB is unavailable"
    );
}
