//! Backup / restore drill against a real PostgreSQL (REQ-PRV-004, REQ-DAT-005).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use jarvis_core::backup::{PgTools, create_backup, read_tombstones, restore_backup};
use jarvis_crypto::{Cipher, Keyring};
use jarvis_domain::Effect;
use jarvis_store::{PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
use tokio_postgres::NoTls;

const CANARY: &str = "CANARY-BACKUP-5c1e77";

struct Env {
    cl: Cluster,
    store: Store,
    tools: PgTools,
    dir: tempfile::TempDir,
}

async fn boot() -> Env {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 8).unwrap();
    store.migrate().await.unwrap();
    let tools = PgTools {
        bin: cl.bin().to_owned(),
        config: cl.config(),
    };
    Env {
        cl,
        store,
        tools,
        dir: tempfile::tempdir().unwrap(),
    }
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

async fn seed(e: &Env) -> (uuid::Uuid, uuid::Uuid) {
    let s = &e.store;
    s.register_principal("dev1", PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    s.add_rule("dev1", "test.append", Effect::Allow, now())
        .await
        .unwrap();
    let keep = s.create_run("dev1", now()).await.unwrap();
    s.add_task_with_params(keep, "k", CANARY, 3, now())
        .await
        .unwrap();
    let gone = s.create_run("dev1", now()).await.unwrap();
    s.add_task(gone, "g", 3, now()).await.unwrap();
    s.cancel_run(gone, now()).await.unwrap();
    (keep, gone)
}

fn cipher(ring: &Keyring) -> Arc<Cipher> {
    Arc::new(Cipher::new(ring.clone()))
}

async fn db_exists(e: &Env, name: &str) -> bool {
    let (c, conn) = e.cl.config().connect(NoTls).await.unwrap();
    tokio::spawn(conn);
    c.query_one(
        "select count(*) from pg_database where datname = $1",
        &[&name],
    )
    .await
    .unwrap()
    .get::<_, i64>(0)
        == 1
}

async fn open(e: &Env, db: &str) -> Store {
    let mut cfg = e.cl.config();
    cfg.dbname(db);
    Store::connect(&cfg, 4).unwrap()
}

fn path(e: &Env, n: &str) -> PathBuf {
    e.dir.path().join(n)
}

#[tokio::test(flavor = "multi_thread")]
async fn encrypted_backup_restores_without_any_plaintext_artifact_and_data_is_intact() {
    let e = boot().await;
    let (keep, _gone) = seed(&e).await;
    let ring = Keyring::generate(1).unwrap();
    let out = path(&e, "b1.jvbk");
    let info = create_backup(&e.tools, "postgres", &cipher(&ring), &e.store, &out)
        .await
        .unwrap();
    assert!(info.plaintext_bytes > 1000);

    // Nothing readable on disk: no SQL, no table names, no canary; files are private.
    let raw = std::fs::read(&out).unwrap();
    for needle in [
        "CREATE TABLE",
        "PostgreSQL database dump",
        "execution",
        "security",
        CANARY,
        "dev1",
    ] {
        assert!(
            !raw.windows(needle.len()).any(|w| w == needle.as_bytes()),
            "plaintext `{needle}` in backup"
        );
    }
    assert_eq!(
        std::fs::metadata(&out).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(!out.with_extension("partial").exists());
    let names: Vec<_> = std::fs::read_dir(e.dir.path())
        .unwrap()
        .map(|x| x.unwrap().file_name())
        .collect();
    assert_eq!(
        names.len(),
        2,
        "only the backup and its sealed sidecar: {names:?}"
    );

    // Restore from the backup keyring alone (no data key, no source database needed).
    let rep = restore_backup(&e.tools, &cipher(&ring), &out, "restored", &[], now())
        .await
        .unwrap();
    assert!(rep.audit_records > 0);
    let r = open(&e, "restored").await;
    let exported = r.export_principal_data("dev1").await.unwrap();
    assert!(exported.contains(CANARY), "task data survived the restore");
    assert_eq!(r.run_state(keep).await.unwrap().unwrap(), "ACTIVE");
    assert_eq!(
        r.verify_audit(None).await.unwrap().records,
        rep.audit_records
    );
    assert_eq!(
        r.authorize("dev1", "test.append").await.unwrap(),
        jarvis_domain::Decision::Allow
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restored_database_does_not_inherit_the_lease_of_the_core_that_was_running() {
    let e = boot().await;
    let ring = Keyring::generate(1).unwrap();
    let c = cipher(&ring);
    // A Core is running (holds the lease) when the backup is taken, as when the owner backs up from the app.
    e.store
        .acquire_core_lease(uuid::Uuid::new_v4(), time::Duration::seconds(300), now())
        .await
        .unwrap();
    let out = path(&e, "lease.jvbk");
    create_backup(&e.tools, "postgres", &c, &e.store, &out)
        .await
        .unwrap();
    restore_backup(&e.tools, &c, &out, "restored", &[], now())
        .await
        .unwrap();
    // A different Core on the restored copy starts at once instead of waiting for a lease that nobody holds.
    let r = open(&e, "restored").await;
    r.acquire_core_lease(uuid::Uuid::new_v4(), time::Duration::seconds(30), now())
        .await
        .expect("the restored database has no live lease holder");
}

#[tokio::test(flavor = "multi_thread")]
async fn tampered_truncated_and_wrong_key_backups_fail_and_leave_no_database() {
    let e = boot().await;
    seed(&e).await;
    let ring = Keyring::generate(1).unwrap();
    let out = path(&e, "b.jvbk");
    create_backup(&e.tools, "postgres", &cipher(&ring), &e.store, &out)
        .await
        .unwrap();
    let good = std::fs::read(&out).unwrap();

    let mut flipped = good.clone();
    let mid = flipped.len() / 2;
    flipped[mid] ^= 0x01;
    let truncated = good[..good.len() - 20].to_vec();
    for (name, bytes, ring) in [
        ("flipped", flipped, ring.clone()),
        ("truncated", truncated, ring.clone()),
        ("wrongkey", good.clone(), Keyring::generate(1).unwrap()),
    ] {
        let p = path(&e, &format!("{name}.jvbk"));
        std::fs::write(&p, bytes).unwrap();
        let target = format!("t_{name}");
        let r = restore_backup(&e.tools, &cipher(&ring), &p, &target, &[], now()).await;
        assert!(r.is_err(), "{name} must fail");
        assert!(
            !db_exists(&e, &target).await,
            "{name}: a partial database was left behind"
        );
    }
    // The original still restores (the failures did not damage anything shared).
    restore_backup(&e.tools, &cipher(&ring), &out, "ok_db", &[], now())
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn key_rotation_keeps_old_backups_restorable_until_the_old_key_is_retired() {
    let e = boot().await;
    seed(&e).await;
    let mut ring = Keyring::generate(1).unwrap();
    let b1 = path(&e, "b1.jvbk");
    create_backup(&e.tools, "postgres", &cipher(&ring), &e.store, &b1)
        .await
        .unwrap();
    let k2 = ring.rotate().unwrap();
    let b2 = path(&e, "b2.jvbk");
    create_backup(&e.tools, "postgres", &cipher(&ring), &e.store, &b2)
        .await
        .unwrap();
    restore_backup(&e.tools, &cipher(&ring), &b1, "from_old_key", &[], now())
        .await
        .unwrap();
    restore_backup(&e.tools, &cipher(&ring), &b2, "from_new_key", &[], now())
        .await
        .unwrap();
    // Only the new key survives: the new backup restores, the old one is deliberately unrecoverable.
    let mut only_new = ring.clone();
    assert!(only_new.retire(1));
    assert_eq!(k2, 2);
    restore_backup(&e.tools, &cipher(&only_new), &b2, "new_only", &[], now())
        .await
        .unwrap();
    assert!(
        restore_backup(&e.tools, &cipher(&only_new), &b1, "old_gone", &[], now())
            .await
            .is_err()
    );
    assert!(!db_exists(&e, "old_gone").await);
}

#[tokio::test(flavor = "multi_thread")]
async fn restoring_an_old_backup_reapplies_deletions_so_obsolete_records_do_not_resurface() {
    let e = boot().await;
    let (keep, gone) = seed(&e).await;
    let ring = Keyring::generate(1).unwrap();
    let c = cipher(&ring);
    let old = path(&e, "old.jvbk");
    create_backup(&e.tools, "postgres", &c, &e.store, &old)
        .await
        .unwrap();
    // The owner deletes a run AFTER the old backup was taken; a newer backup carries the tombstone.
    e.store.delete_run(gone, now()).await.unwrap();
    assert_eq!(e.store.tombstones().await.unwrap().len(), 1);
    let new = path(&e, "new.jvbk");
    let info = create_backup(&e.tools, "postgres", &c, &e.store, &new)
        .await
        .unwrap();
    assert_eq!(info.tombstones, 1);

    // Restoring only the old backup resurrects the run: this is the failure mode to guard against.
    restore_backup(&e.tools, &c, &old, "naive", &[], now())
        .await
        .unwrap();
    assert!(
        open(&e, "naive")
            .await
            .run_state(gone)
            .await
            .unwrap()
            .is_some()
    );
    // Restoring the old backup with the newest tombstone ledger removes it again.
    let ledger = read_tombstones(&c, &new).unwrap();
    let rep = restore_backup(&e.tools, &c, &old, "reapplied", &ledger, now())
        .await
        .unwrap();
    assert!(rep.purged > 0);
    let r = open(&e, "reapplied").await;
    assert!(r.run_state(gone).await.unwrap().is_none());
    assert!(r.run_state(keep).await.unwrap().is_some());
    assert_eq!(r.tombstones().await.unwrap().len(), 1);
    assert!(r.verify_audit(None).await.is_ok());
    // A sidecar edited by an attacker no longer authenticates.
    let side = new.with_extension("jvbk.tombstones");
    let mut bytes = std::fs::read(&side).unwrap();
    bytes[10] ^= 1;
    std::fs::write(&side, bytes).unwrap();
    assert!(read_tombstones(&c, &new).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn export_and_deletion_controls_work_and_active_runs_cannot_be_deleted() {
    let e = boot().await;
    let (keep, gone) = seed(&e).await;
    let json = e.store.export_principal_data("dev1").await.unwrap();
    assert!(json.contains(&keep.to_string()) && json.contains(&gone.to_string()));
    let err = e.store.delete_run(keep, now()).await.unwrap_err();
    assert!(matches!(err, jarvis_store::StoreError::Rejected(d) if d.code == "run.active"));
    e.store.delete_run(gone, now()).await.unwrap();
    assert!(
        !e.store
            .export_principal_data("dev1")
            .await
            .unwrap()
            .contains(&gone.to_string())
    );
    assert!(e.store.verify_audit(None).await.is_ok());
    let _ = Path::new("/");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_migration_restores_goals_and_memory_without_repeating_executed_work() {
    use jarvis_domain::Scope;
    use jarvis_domain::autonomy::{GoalDraft, GoalState, Schedule, Trigger};
    use jarvis_store::{FireOutcome, NewMemory};

    let e = boot().await;
    let ring = Keyring::generate(1).unwrap();
    let c = cipher(&ring);
    let s = Store::connect(&e.cl.config(), 4)
        .unwrap()
        .with_cipher(c.clone());
    let t = now();
    s.register_principal("dev1", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    s.add_rule("dev1", "goal.activate", Effect::Allow, t)
        .await
        .unwrap();
    let goal = s
        .create_goal(
            "dev1",
            &GoalDraft {
                description: "keep notes tidy".into(),
                criteria: vec![("index".into(), "an index exists".into())],
                scope: Scope::new(["fs.read"], "notes"),
                budget_runs: 5,
            },
            3,
            None,
            None,
            t,
        )
        .await
        .unwrap();
    s.transition_goal(goal, GoalState::Approved, "dev1", "", t)
        .await
        .unwrap();
    s.transition_goal(goal, GoalState::Active, "dev1", "", t)
        .await
        .unwrap();
    let trig = Trigger {
        source: "file.changed".into(),
        predicate: String::new(),
        tz_offset_min: 0,
        schedule: Schedule::Event,
        cooldown_secs: 0,
        expires_at: (t + time::Duration::days(30)).unix_timestamp(),
    };
    s.create_trigger(goal, &trig, "dev1", t).await.unwrap();
    s.remember(
        &NewMemory {
            principal: "dev1",
            mtype: "user",
            scope: "global",
            classification: "internal",
            content: "prefers green tea",
            source_kind: "owner_stated",
            source_ref: "chat:turn-1",
            confirmed: true,
            confidence: None,
            retention_days: None,
            valid_until: None,
        },
        t,
    )
    .await
    .unwrap();
    let first = s.fire_event("file.changed", &[], "evt-1", t).await.unwrap();
    assert!(matches!(first[0].1, FireOutcome::Started(_)));

    // Quiesce is the caller stopping writers; then an encrypted backup and a restore into a new database.
    let out = path(&e, "migrate.jvbk");
    create_backup(&e.tools, "postgres", &c, &s, &out)
        .await
        .unwrap();
    restore_backup(&e.tools, &c, &out, "migrated", &[], now())
        .await
        .unwrap();
    let mut cfg = e.cl.config();
    cfg.dbname("migrated");
    let r = Store::connect(&cfg, 4).unwrap().with_cipher(c);

    let g = r.goal_row(goal).await.unwrap().unwrap();
    assert_eq!((g.state, g.runs_started), (GoalState::Active, 1));
    let mem = r.export_memories("dev1").await.unwrap();
    assert_eq!(mem.len(), 1);
    assert_eq!(
        mem[0].0.content, "prefers green tea",
        "memory is restored and opens with the same key"
    );
    // The event that already ran is recognised and does not run again; a new one does.
    let again = r
        .fire_event("file.changed", &[], "evt-1", now())
        .await
        .unwrap();
    assert_eq!(again[0].1, FireOutcome::Duplicate);
    assert_eq!(r.goal_row(goal).await.unwrap().unwrap().runs_started, 1);
    let next = r
        .fire_event("file.changed", &[], "evt-2", now())
        .await
        .unwrap();
    assert!(matches!(next[0].1, FireOutcome::Started(_)));
    assert_eq!(r.goal_row(goal).await.unwrap().unwrap().runs_started, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_migration_seals_the_source_keeps_ids_and_leaves_exactly_one_authoritative_core() {
    use jarvis_store::Store as S;
    let e = boot().await;
    let ring = Keyring::generate(1).unwrap();
    let c = cipher(&ring);
    let src = S::connect(&e.cl.config(), 4)
        .unwrap()
        .with_cipher(c.clone());
    let t = now();
    src.register_principal("dev1", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    src.register_principal("agent1", PrincipalKind::Agent, t)
        .await
        .unwrap();
    let run = src.create_run("dev1", t).await.unwrap();
    let core_a = uuid::Uuid::new_v4();
    src.acquire_core_lease(core_a, time::Duration::seconds(30), t)
        .await
        .unwrap();

    // Quiesce: only the owner seals, the running Core loses its lease, nobody can take it again.
    let denied = src.seal_for_migration("agent1", t).await.unwrap_err();
    assert!(matches!(&denied, jarvis_store::StoreError::Rejected(d) if d.code == "owner.only"));
    src.seal_for_migration("dev1", t).await.unwrap();
    assert!(
        src.renew_core_lease(core_a, time::Duration::seconds(30), t)
            .await
            .is_err()
    );
    let again = src
        .acquire_core_lease(uuid::Uuid::new_v4(), time::Duration::seconds(30), t)
        .await
        .unwrap_err();
    assert!(matches!(&again, jarvis_store::StoreError::Rejected(d) if d.code == "core.sealed"));

    // Snapshot, verify, restore on the destination.
    let out = path(&e, "move.jvbk");
    create_backup(&e.tools, "postgres", &c, &src, &out)
        .await
        .unwrap();
    restore_backup(&e.tools, &c, &out, "dest", &[], now())
        .await
        .unwrap();
    let mut cfg = e.cl.config();
    cfg.dbname("dest");
    let dst = S::connect(&cfg, 4).unwrap().with_cipher(c);
    assert_eq!(
        dst.run_state(run).await.unwrap().as_deref(),
        Some("ACTIVE"),
        "the same ids survive the move"
    );
    // The copy is sealed too until the owner activates it: still no second writer.
    let sealed = dst
        .acquire_core_lease(uuid::Uuid::new_v4(), time::Duration::seconds(30), now())
        .await
        .unwrap_err();
    assert!(matches!(&sealed, jarvis_store::StoreError::Rejected(d) if d.code == "core.sealed"));
    assert!(dst.activate_migrated("agent1", now()).await.is_err());
    dst.activate_migrated("dev1", now()).await.unwrap();
    let core_b = uuid::Uuid::new_v4();
    dst.acquire_core_lease(core_b, time::Duration::seconds(30), now())
        .await
        .unwrap();
    // The source stays sealed for good: the old installation cannot come back as a second writer.
    let late = src
        .acquire_core_lease(uuid::Uuid::new_v4(), time::Duration::seconds(30), now())
        .await
        .unwrap_err();
    assert!(matches!(&late, jarvis_store::StoreError::Rejected(d) if d.code == "core.sealed"));
    assert!(dst.verify_audit(None).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forgotten_memory_does_not_come_back_from_an_old_backup() {
    use jarvis_store::{MemoryFilter, NewMemory};
    const MEM_CANARY: &str = "CANARY-MEMORY-77d1";
    let e = boot().await;
    let ring = Keyring::generate(1).unwrap();
    let c = cipher(&ring);
    let s = Store::connect(&e.cl.config(), 4)
        .unwrap()
        .with_cipher(c.clone());
    let t = now();
    s.register_principal("dev1", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    let id = s
        .remember(
            &NewMemory {
                principal: "dev1",
                mtype: "user",
                scope: "global",
                classification: "internal",
                content: MEM_CANARY,
                source_kind: "owner_stated",
                source_ref: "chat:1",
                confirmed: true,
                confidence: None,
                retention_days: None,
                valid_until: None,
            },
            t,
        )
        .await
        .unwrap()
        .memory_id;
    let old = path(&e, "old.jvbk");
    create_backup(&e.tools, "postgres", &c, &s, &old)
        .await
        .unwrap();
    // The owner forgets it after that backup; a newer backup carries the tombstone.
    assert!(s.forget_memory("dev1", id, now()).await.unwrap());
    let new = path(&e, "new.jvbk");
    create_backup(&e.tools, "postgres", &c, &s, &new)
        .await
        .unwrap();

    let scopes = ["global".to_owned()];
    let filter = MemoryFilter {
        principal: "dev1",
        scopes: &scopes,
        max_class: 2,
        mtype: None,
        now: now(),
        limit: 50,
    };
    let reach = |st: Store| {
        let filter = filter.clone();
        async move {
            let found = st
                .memory_candidates(&filter)
                .await
                .unwrap()
                .iter()
                .any(|m| m.content.contains(MEM_CANARY));
            let exported = st
                .export_memories("dev1")
                .await
                .unwrap()
                .iter()
                .any(|(m, h)| {
                    m.content.contains(MEM_CANARY) || h.iter().any(|x| x.1.contains(MEM_CANARY))
                });
            (found, exported)
        }
    };
    // The naive restore of the old backup resurrects it: the failure mode this drill guards against.
    restore_backup(&e.tools, &c, &old, "naive", &[], now())
        .await
        .unwrap();
    let mut cfg = e.cl.config();
    cfg.dbname("naive");
    assert_eq!(
        reach(Store::connect(&cfg, 4).unwrap().with_cipher(c.clone())).await,
        (true, true)
    );
    // With the newest tombstone ledger the canary is gone from search, export and history.
    let ledger = read_tombstones(&c, &new).unwrap();
    restore_backup(&e.tools, &c, &old, "reapplied", &ledger, now())
        .await
        .unwrap();
    cfg.dbname("reapplied");
    let r = Store::connect(&cfg, 4).unwrap().with_cipher(c);
    assert_eq!(reach(r.clone()).await, (false, false));
    assert!(r.get_memory("dev1", id).await.unwrap().is_none());
    assert!(r.verify_audit(None).await.is_ok());
}
