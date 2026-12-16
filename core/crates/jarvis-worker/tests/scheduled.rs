//! REQ-DEP-001 with the UI closed: no client socket is even served. The Core's own scheduler fires an
//! authorized trigger and a real worker process completes the task it carries, exactly once.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use jarvis_core::Daemon;
use jarvis_domain::autonomy::{GoalDraft, GoalState, Schedule, Trigger};
use jarvis_domain::{Clock, Effect, Scope};
use jarvis_store::{PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;

struct Real;
impl Clock for Real {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scheduled_task_completes_with_no_ui_connected_and_only_the_owner_can_attach_it() {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 8).unwrap();
    let daemon = Daemon::with_lease_ttl(
        store.clone(),
        Arc::new(Real),
        None,
        time::Duration::seconds(3),
    );
    daemon.start().await.unwrap();
    let worker_sock = cl.dir().join("worker.sock");
    // The client socket is served (that is where the Core's scheduler loop lives) but no client ever connects.
    let main_sock = cl.dir().join("core.sock");
    let (d0, ms) = (daemon.clone(), main_sock.clone());
    tokio::spawn(async move { d0.serve(&ms, std::future::pending::<()>()).await.unwrap() });
    let d = daemon.clone();
    let ws = worker_sock.clone();
    tokio::spawn(async move {
        d.serve_workers(&ws, std::future::pending::<()>())
            .await
            .unwrap()
    });
    for _ in 0..100 {
        if worker_sock.exists() && main_sock.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let t = OffsetDateTime::now_utc();
    store
        .register_principal("owner", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    store
        .register_principal("worker-1", PrincipalKind::Service, t)
        .await
        .unwrap();
    store
        .add_rule("worker-1", "worker.execute", Effect::Allow, t)
        .await
        .unwrap();
    store
        .add_rule("owner", "goal.activate", Effect::Allow, t)
        .await
        .unwrap();
    let out = tempfile::tempdir().unwrap();
    let file = out.path().join("scheduled.txt");

    let goal = store
        .create_goal(
            "owner",
            &GoalDraft {
                description: "daily note".into(),
                criteria: vec![("k".into(), "t".into())],
                scope: Scope::new(["fs.append_line"], "n"),
                budget_runs: 5,
            },
            3,
            None,
            None,
            t,
        )
        .await
        .unwrap();
    store
        .transition_goal(goal, GoalState::Approved, "owner", "", t)
        .await
        .unwrap();
    let trig = Trigger {
        source: "schedule".into(),
        predicate: String::new(),
        tz_offset_min: 0,
        schedule: Schedule::Every { secs: 3600 },
        cooldown_secs: 0,
        expires_at: (t + time::Duration::days(1)).unix_timestamp(),
    };
    let tid = store
        .create_trigger(goal, &trig, "owner", t - time::Duration::hours(2))
        .await
        .unwrap();
    // Only the owner can attach a task to a trigger; a service principal cannot.
    let params = format!("{}\nscheduled-line\n0\n0", file.display());
    assert!(
        store
            .set_trigger_task(tid, "fs.append_line", &params, "worker-1", t)
            .await
            .is_err()
    );
    assert!(
        store
            .set_trigger_task(tid, "Bad Kind!", &params, "owner", t)
            .await
            .is_err()
    );
    store
        .set_trigger_task(tid, "fs.append_line", &params, "owner", t)
        .await
        .unwrap();

    // Only now does the goal become ACTIVE, so the trigger cannot fire before it carries its task.
    store
        .transition_goal(goal, GoalState::Active, "owner", "", t)
        .await
        .unwrap();
    // A real worker process; nothing else is connected to the Core.
    let mut worker = Command::new(env!("CARGO_BIN_EXE_jarvis-worker"))
        .arg("--socket")
        .arg(&worker_sock)
        .args([
            "--principal",
            "worker-1",
            "--worker-id",
            "w1",
            "--lease-secs",
            "2",
            "--idle-exit-ms",
            "20000",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut done = false;
    for _ in 0..400 {
        if std::fs::read_to_string(&file).is_ok_and(|s| s.lines().any(|l| l == "scheduled-line")) {
            done = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if !done {
        let (c, conn) = cl.config().connect(tokio_postgres::NoTls).await.unwrap();
        tokio::spawn(conn);
        let fires: i64 = c
            .query_one("select count(*) from core.trigger_fire", &[])
            .await
            .unwrap()
            .get(0);
        let tasks: Vec<String> = c
            .query(
                "select kind||':'||state||':'||attempts from execution.task",
                &[],
            )
            .await
            .unwrap()
            .iter()
            .map(|r| r.get(0))
            .collect();
        let w = worker.try_wait();
        panic!("the scheduled task never ran: fires={fires} tasks={tasks:?} worker={w:?}");
    }
    // The task is recorded as finished and the effect happened exactly once, even after more ticks.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 1);
    let (c, conn) = cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let state: String = c
        .query_one(
            "select t.state from execution.task t join core.trigger_fire f on f.run_id = t.run_id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(state, "SUCCEEDED");
    assert_eq!(store.goal_row(goal).await.unwrap().unwrap().runs_started, 1);
    let _ = worker.kill();
    let _ = worker.wait();
}
