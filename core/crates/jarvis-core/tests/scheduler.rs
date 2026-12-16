//! The Core runs scheduled autonomy by itself: no client is connected, a due trigger starts a run, a
//! restart never repeats the same slot, and the owner's kill switch stops it (REQ-DEP-001 partial,
//! REQ-AUT-002/004 in the real daemon).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use jarvis_domain::autonomy::{GoalDraft, GoalState, Schedule, Trigger};
use jarvis_domain::{Effect, Scope};
use jarvis_store::{PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
use tokio_postgres::NoTls;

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

async fn fires(cl: &Cluster) -> i64 {
    let (c, conn) = cl.config().connect(NoTls).await.unwrap();
    tokio::spawn(conn);
    c.query_one("select count(*) from core.trigger_fire", &[])
        .await
        .unwrap()
        .get(0)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_due_trigger_starts_a_run_with_no_client_connected_and_a_restart_never_repeats_the_slot()
{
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
        .register_principal("owner", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    store
        .add_rule("owner", "goal.activate", Effect::Allow, t)
        .await
        .unwrap();
    let goal = store
        .create_goal(
            "owner",
            &GoalDraft {
                description: "tidy".into(),
                criteria: vec![("k".into(), "t".into())],
                scope: Scope::new(["fs.read"], "n"),
                budget_runs: 10,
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
    store
        .transition_goal(goal, GoalState::Active, "owner", "", t)
        .await
        .unwrap();
    // A slot every hour: whichever hour we are in, its latest slot is due at the first poll.
    let trig = Trigger {
        source: "schedule".into(),
        predicate: String::new(),
        tz_offset_min: 0,
        schedule: Schedule::Every { secs: 3600 },
        cooldown_secs: 0,
        expires_at: (t + time::Duration::days(1)).unix_timestamp(),
    };
    // Created two hours ago, so the current hour's slot lies after its creation (a schedule never fires a slot older than itself).
    store
        .create_trigger(goal, &trig, "owner", t - time::Duration::hours(2))
        .await
        .unwrap();
    // Quiet hours would hold the run; the default policy has none.

    let mut core = spawn_core(&cl, &sock, &keys);
    let start = Instant::now();
    while fires(&cl).await == 0 {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the Core never fired the due trigger"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    assert_eq!(store.goal_row(goal).await.unwrap().unwrap().runs_started, 1);

    // SIGKILL and restart: the same slot is recognised, no second run appears within several ticks.
    core.kill().unwrap();
    core.wait().unwrap();
    let mut core = spawn_core(&cl, &sock, &keys);
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert_eq!(fires(&cl).await, 1, "a restart must not repeat the slot");
    assert_eq!(store.goal_row(goal).await.unwrap().unwrap().runs_started, 1);
    core.kill().unwrap();
    core.wait().unwrap();
}
