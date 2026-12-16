//! Goals, automations, kill switch, audit and devices through the real Core, real gRPC and PostgreSQL.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    AddTriggerRequest, AttestRequest, AuditRequest, AutonomyRequest, AutonomySwitchRequest,
    CreateGoalRequest, DevicesRequest, GoalStepSpec, ListGoalsRequest, ListTriggersRequest,
    MoveGoalRequest, OverviewRequest, ReadyRequest, RunGoalNowRequest, SetLevelRequest,
    SetPolicyRequest, SetTriggerRequest, automation_service_client::AutomationServiceClient,
    health_service_client::HealthServiceClient, security_service_client::SecurityServiceClient,
    system_service_client::SystemServiceClient,
};
use jarvis_testkit::Cluster;
use tokio::net::UnixStream;
use tonic::Code;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

fn spawn_core(cl: &Cluster, sock: &Path, keys: &Path, ws: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
        .arg("--socket")
        .arg(sock)
        .arg("--pg-socket-dir")
        .arg(cl.dir())
        .args([
            "--pg-user",
            "jarvis",
            "--owner-principal",
            "owner",
            "--lease-ttl-secs",
            "2",
        ])
        .arg("--key-file")
        .arg(keys)
        .arg("--workspace-root")
        .arg(ws)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

async fn connect(sock: &Path) -> Channel {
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
        if let Ok(ch) = attempt
            && HealthServiceClient::new(ch.clone())
                .ready(ReadyRequest {})
                .await
                .is_ok_and(|r| r.into_inner().ready)
        {
            return ch;
        }
        assert!(
            start.elapsed() < Duration::from_secs(25),
            "Core did not become ready"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn goals_schedules_kill_switch_and_audit_work_end_to_end() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    assert!(
        Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
            .arg("init-keys")
            .arg(&keys)
            .status()
            .unwrap()
            .success()
    );
    let mut core = spawn_core(&cl, &sock, &keys, &ws);
    let ch = connect(&sock).await;
    let mut a = AutomationServiceClient::new(ch.clone());
    let mut sec = SecurityServiceClient::new(ch);
    let o = "owner".to_owned();

    // A goal without measurable criteria does not exist.
    let none = a
        .create_goal(CreateGoalRequest {
            principal_id: o.clone(),
            description: "tidy".into(),
            criteria: vec![],
            actions: vec!["tool.fs.tree".into()],
            budget_runs: 3,
            priority: 3,
            steps: vec![],
        })
        .await
        .unwrap_err();
    assert_eq!(none.code(), Code::InvalidArgument);

    let goal = a
        .create_goal(CreateGoalRequest {
            principal_id: o.clone(),
            description: "Keep the workspace listed".into(),
            criteria: vec!["a listing exists".into(), "no error in the last run".into()],
            actions: vec!["tool.fs.tree".into()],
            budget_runs: 5,
            priority: 2,
            steps: vec![],
        })
        .await
        .unwrap()
        .into_inner()
        .goal_id;
    let listed = a
        .list_goals(ListGoalsRequest {
            principal_id: o.clone(),
        })
        .await
        .unwrap()
        .into_inner()
        .goals;
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (
            listed[0].state.as_str(),
            listed[0].criteria_total,
            listed[0].criteria_met
        ),
        ("DRAFT", 2, 0)
    );

    // A trigger needs an approved goal.
    let trig = |kind: &str| AddTriggerRequest {
        principal_id: "owner".into(),
        goal_id: goal.clone(),
        kind: kind.into(),
        every_seconds: 3600,
        minute_of_day: 9 * 60,
        tz_offset_min: 60,
        valid_days: 30,
        event_dir: String::new(),
    };
    assert_eq!(
        a.add_trigger(trig("every")).await.unwrap_err().code(),
        Code::FailedPrecondition
    );
    let mv = |to: &str| MoveGoalRequest {
        principal_id: "owner".into(),
        goal_id: goal.clone(),
        to: to.into(),
        note: String::new(),
    };
    assert_eq!(
        a.move_goal(mv("approved"))
            .await
            .unwrap()
            .into_inner()
            .state,
        "APPROVED"
    );
    assert_eq!(
        a.move_goal(mv("completed")).await.unwrap_err().code(),
        Code::FailedPrecondition,
        "not a legal move yet"
    );
    let t = a
        .add_trigger(trig("daily"))
        .await
        .unwrap()
        .into_inner()
        .trigger_id;
    assert_eq!(
        a.add_trigger(AddTriggerRequest {
            every_seconds: 10,
            ..trig("every")
        })
        .await
        .unwrap_err()
        .code(),
        Code::InvalidArgument,
        "never more often than once a minute"
    );
    let triggers = a
        .list_triggers(ListTriggersRequest {
            principal_id: o.clone(),
        })
        .await
        .unwrap()
        .into_inner()
        .triggers;
    assert_eq!(
        (
            triggers.len(),
            triggers[0].kind.as_str(),
            triggers[0].arg,
            triggers[0].enabled
        ),
        (1, "daily", 540, true)
    );
    a.set_trigger(SetTriggerRequest {
        principal_id: o.clone(),
        trigger_id: t,
        enabled: false,
    })
    .await
    .unwrap();
    assert!(
        !a.list_triggers(ListTriggersRequest {
            principal_id: o.clone()
        })
        .await
        .unwrap()
        .into_inner()
        .triggers[0]
            .enabled
    );

    // Completion needs every criterion verified.
    assert_eq!(
        a.move_goal(mv("active")).await.unwrap().into_inner().state,
        "ACTIVE"
    );
    assert_eq!(
        a.move_goal(mv("completed")).await.unwrap_err().code(),
        Code::FailedPrecondition
    );
    for key in ["c1", "c2"] {
        a.attest(AttestRequest {
            principal_id: o.clone(),
            goal_id: goal.clone(),
            key: key.into(),
            ok: true,
            detail: "checked by the owner".into(),
        })
        .await
        .unwrap();
    }
    assert_eq!(
        a.move_goal(mv("completed"))
            .await
            .unwrap()
            .into_inner()
            .state,
        "COMPLETED"
    );

    // The kill switch is the owner's, visible, and reversible only by the owner.
    let sw = a
        .set_autonomy(AutonomySwitchRequest {
            principal_id: o.clone(),
            suspend: true,
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(sw.runs_cancelled, 0);
    assert!(
        a.autonomy(AutonomyRequest {
            principal_id: o.clone()
        })
        .await
        .unwrap()
        .into_inner()
        .suspended
    );
    a.set_autonomy(AutonomySwitchRequest {
        principal_id: o.clone(),
        suspend: false,
    })
    .await
    .unwrap();
    assert!(
        !a.autonomy(AutonomyRequest {
            principal_id: o.clone()
        })
        .await
        .unwrap()
        .into_inner()
        .suspended
    );

    // The owner's limits are editable, range-checked, and visible back.
    let pol = |runs: u32, conc: u32, secs: i64| SetPolicyRequest {
        principal_id: "owner".into(),
        quiet_start: 22 * 60,
        quiet_end: 7 * 60,
        tz_offset_min: 60,
        max_runs_per_day: runs,
        max_concurrent: conc,
        max_run_secs: secs,
    };
    assert_eq!(
        a.set_policy(pol(0, 2, 600)).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    assert_eq!(
        a.set_policy(pol(10, 9, 600)).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    a.set_policy(pol(7, 3, 900)).await.unwrap();
    let got = a
        .autonomy(AutonomyRequest {
            principal_id: o.clone(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        (
            got.quiet_start,
            got.quiet_end,
            got.max_runs_per_day,
            got.max_concurrent,
            got.max_run_secs
        ),
        (1320, 420, 7, 3, 900)
    );

    // Nobody else can use any of it.
    assert_eq!(
        a.list_goals(ListGoalsRequest {
            principal_id: "stranger".into()
        })
        .await
        .unwrap_err()
        .code(),
        Code::PermissionDenied
    );
    assert_eq!(
        a.set_autonomy(AutonomySwitchRequest {
            principal_id: "stranger".into(),
            suspend: true
        })
        .await
        .unwrap_err()
        .code(),
        Code::PermissionDenied
    );

    // The audit chain verifies and records what happened above, including the kill switch.
    let audit = sec
        .audit(AuditRequest {
            principal_id: o.clone(),
            limit: 50,
        })
        .await
        .unwrap()
        .into_inner();
    assert!(audit.intact && audit.records > 0, "{}", audit.problem);
    assert!(
        audit.tail.iter().any(|l| l.action == "autonomy.suspended")
            && audit.tail.iter().any(|l| l.action == "autonomy.resumed")
    );
    assert!(
        sec.devices(DevicesRequest { principal_id: o })
            .await
            .unwrap()
            .into_inner()
            .devices
            .is_empty()
    );

    core.kill().unwrap();
    core.wait().unwrap();
}

fn step(tool: &str, args: &[(&str, &str)], criterion: &str) -> GoalStepSpec {
    GoalStepSpec {
        tool: tool.into(),
        args: args
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        criterion_key: criterion.into(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approved_goal_runs_its_read_only_steps_on_schedule_and_never_beyond_its_level() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    std::fs::create_dir_all(ws.join("notes")).unwrap();
    std::fs::write(ws.join("notes/todo.txt"), "milk\n").unwrap();
    std::fs::write(ws.join("secret.txt"), "hidden").unwrap();
    assert!(
        Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
            .arg("init-keys")
            .arg(&keys)
            .status()
            .unwrap()
            .success()
    );
    let mut core = spawn_core(&cl, &sock, &keys, &ws);
    let chan = connect(&sock).await;
    let mut sys = SystemServiceClient::new(chan.clone());
    let mut a = AutomationServiceClient::new(chan);
    let o = "owner".to_owned();
    let goal = |desc: &str, actions: &[&str], steps: Vec<GoalStepSpec>| CreateGoalRequest {
        principal_id: "owner".into(),
        description: desc.into(),
        criteria: vec!["the listing was produced".into()],
        actions: actions.iter().map(|x| (*x).to_owned()).collect(),
        budget_runs: 5,
        priority: 3,
        steps,
    };

    // Steps are validated when the goal is written: no writes, nothing outside the goal's scope, no invented tools.
    for bad in [
        step(
            "fs.write",
            &[("path", "a.txt"), ("content", "x"), ("expected", "absent")],
            "",
        ),
        step("fs.read", &[("path", "notes/todo.txt")], ""),
        step("nope.tool", &[], ""),
        step("fs.tree", &[("path", ".")], "c9"),
        step("fs.tree", &[("wrong", "x")], ""),
    ] {
        let e = a
            .create_goal(goal("bad", &["tool.fs.tree", "tool.fs.write"], vec![bad]))
            .await
            .unwrap_err();
        assert_eq!(e.code(), Code::InvalidArgument, "{}", e.message());
    }

    // Goal A may run at the level the owner grants; goal B asks for a tool the owner never raised above L0.
    let ga = a
        .create_goal(goal(
            "Keep a listing",
            &["tool.fs.tree", "tool.time.now"],
            vec![
                step("fs.tree", &[("path", ".")], "c1"),
                step("time.now", &[], ""),
            ],
        ))
        .await
        .unwrap()
        .into_inner()
        .goal_id;
    let gb = a
        .create_goal(goal(
            "Read a note",
            &["tool.fs.read"],
            vec![step("fs.read", &[("path", "notes/todo.txt")], "c1")],
        ))
        .await
        .unwrap()
        .into_inner()
        .goal_id;
    let level = |cap: &str, level: i32| SetLevelRequest {
        principal_id: "owner".into(),
        capability: cap.into(),
        level,
    };
    assert_eq!(
        a.set_level(level("tool.fs.write", 3))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument,
        "a write can never be made autonomous"
    );
    assert_eq!(
        a.set_level(SetLevelRequest {
            principal_id: "stranger".into(),
            capability: "tool.fs.tree".into(),
            level: 3
        })
        .await
        .unwrap_err()
        .code(),
        Code::PermissionDenied
    );
    a.set_level(level("tool.fs.tree", 3)).await.unwrap();
    a.set_level(level("tool.time.now", 3)).await.unwrap();
    for g in [&ga, &gb] {
        for to in ["approved", "active"] {
            a.move_goal(MoveGoalRequest {
                principal_id: o.clone(),
                goal_id: g.clone(),
                to: to.into(),
                note: String::new(),
            })
            .await
            .unwrap();
        }
        a.add_trigger(AddTriggerRequest {
            principal_id: o.clone(),
            goal_id: g.clone(),
            kind: "every".into(),
            every_seconds: 60,
            minute_of_day: 0,
            tz_offset_min: 0,
            valid_days: 7,
            event_dir: String::new(),
        })
        .await
        .unwrap();
    }
    let lv = a
        .autonomy(AutonomyRequest {
            principal_id: o.clone(),
        })
        .await
        .unwrap()
        .into_inner()
        .levels;
    assert!(
        lv.iter()
            .any(|l| l.capability == "tool.fs.tree" && l.level == 3)
    );
    assert!(
        lv.iter()
            .any(|l| l.capability == "tool.fs.read" && l.level == 0)
    );

    // The next minute boundary starts both runs; wait for their results.
    let start = Instant::now();
    let (info_a, info_b) = loop {
        let goals = a
            .list_goals(ListGoalsRequest {
                principal_id: o.clone(),
            })
            .await
            .unwrap()
            .into_inner()
            .goals;
        let pick = |id: &str| goals.iter().find(|g| g.goal_id == id).cloned().unwrap();
        let (x, y) = (pick(&ga), pick(&gb));
        if x.results.len() >= 2 && !y.results.is_empty() {
            break (x, y);
        }
        assert!(
            start.elapsed() < Duration::from_secs(150),
            "no autonomous run finished: {x:?} {y:?}"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    let mut ra = info_a.results.clone();
    ra.sort_by_key(|r| r.ord);
    assert_eq!(
        (ra[0].tool.as_str(), ra[0].state.as_str()),
        ("fs.tree", "SUCCEEDED")
    );
    assert!(ra[0].detail.contains("notes/todo.txt"), "{}", ra[0].detail);
    assert_eq!(
        (ra[1].tool.as_str(), ra[1].state.as_str()),
        ("time.now", "SUCCEEDED")
    );
    assert!(ra[1].detail.contains("UTC"));
    assert_eq!(
        info_a.criteria_met, 1,
        "the Core's own observation evidenced the criterion"
    );
    assert_eq!(info_b.results[0].state, "HELD");
    assert!(
        info_b.results[0].detail.contains("below L3"),
        "{}",
        info_b.results[0].detail
    );
    assert_eq!(info_b.criteria_met, 0, "a held step proves nothing");

    // Runs end: they no longer occupy the concurrency allowance.
    let again = a
        .autonomy(AutonomyRequest { principal_id: o })
        .await
        .unwrap()
        .into_inner();
    assert!(again.starts_24h >= 2);

    // The dashboard's facts about the Core are measured, not invented: counts match what this test created.
    let e = sys
        .overview(OverviewRequest {})
        .await
        .unwrap()
        .into_inner()
        .engine
        .unwrap();
    assert!(e.database_ok && e.database_ping_ms < 2000);
    assert_eq!(e.goals_total, 2);
    assert_eq!(e.goals_active, 2);
    assert!(e.audit_records > 0 && e.tool_runs_24h >= 2);
    assert!(!e.version.is_empty() && !e.autonomy_suspended);

    core.kill().unwrap();
    core.wait().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_change_in_the_chosen_folder_starts_the_goal_once_and_other_folders_do_not() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    std::fs::create_dir_all(ws.join("notes")).unwrap();
    std::fs::write(ws.join("notes/todo.txt"), "milk\n").unwrap();
    assert!(
        Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
            .arg("init-keys")
            .arg(&keys)
            .status()
            .unwrap()
            .success()
    );
    let mut core = spawn_core(&cl, &sock, &keys, &ws);
    let mut a = AutomationServiceClient::new(connect(&sock).await);
    let o = "owner".to_owned();
    let g = a
        .create_goal(CreateGoalRequest {
            principal_id: o.clone(),
            description: "Note when a note changes".into(),
            criteria: vec!["the clock was read".into()],
            actions: vec!["tool.time.now".into()],
            budget_runs: 5,
            priority: 3,
            steps: vec![step("time.now", &[], "c1")],
        })
        .await
        .unwrap()
        .into_inner()
        .goal_id;
    a.set_level(SetLevelRequest {
        principal_id: o.clone(),
        capability: "tool.time.now".into(),
        level: 3,
    })
    .await
    .unwrap();
    for to in ["approved", "active"] {
        a.move_goal(MoveGoalRequest {
            principal_id: o.clone(),
            goal_id: g.clone(),
            to: to.into(),
            note: String::new(),
        })
        .await
        .unwrap();
    }
    let add = |dir: &str| AddTriggerRequest {
        principal_id: "owner".into(),
        goal_id: g.clone(),
        kind: "event".into(),
        every_seconds: 0,
        minute_of_day: 0,
        tz_offset_min: 0,
        valid_days: 7,
        event_dir: dir.into(),
    };
    assert_eq!(
        a.add_trigger(add("../outside")).await.unwrap_err().code(),
        Code::InvalidArgument,
        "a folder outside the workspace is refused"
    );
    a.add_trigger(add("notes")).await.unwrap();
    let results = |a: &mut AutomationServiceClient<Channel>| {
        let (mut a, o) = (a.clone(), o.clone());
        let g = g.clone();
        async move {
            a.list_goals(ListGoalsRequest { principal_id: o })
                .await
                .unwrap()
                .into_inner()
                .goals
                .into_iter()
                .find(|x| x.goal_id == g)
                .unwrap()
                .results
                .len()
        }
    };
    // Let the Core take its baseline of the workspace, then change a file elsewhere: nothing starts.
    tokio::time::sleep(Duration::from_secs(4)).await;
    std::fs::write(ws.join("elsewhere.txt"), "x").unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(
        results(&mut a).await,
        0,
        "a change outside the folder is not an event for it"
    );
    // A change inside the folder starts exactly one run.
    std::fs::write(ws.join("notes/new.txt"), "bread").unwrap();
    let start = Instant::now();
    while results(&mut a).await == 0 {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the file event never started the goal"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(results(&mut a).await, 1, "one change is one run");
    // "Run now": the owner starts one run through the same gate; a second one right away waits; a stranger cannot.
    let now = |a: &mut AutomationServiceClient<Channel>, who: &str| {
        let (mut a, g, who) = (a.clone(), g.clone(), who.to_owned());
        async move {
            a.run_goal_now(RunGoalNowRequest {
                principal_id: who,
                goal_id: g,
            })
            .await
        }
    };
    let first = now(&mut a, "owner").await.unwrap().into_inner();
    assert_eq!(first.outcome, "started", "{first:?}");
    let second = now(&mut a, "owner").await.unwrap().into_inner();
    assert_eq!(
        (second.outcome.as_str(), second.reason.as_str()),
        ("held", "wait a minute between manual runs")
    );
    assert_eq!(
        now(&mut a, "stranger").await.unwrap_err().code(),
        Code::PermissionDenied
    );
    let start = Instant::now();
    while results(&mut a).await < 2 {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the manual run never produced a result"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    core.kill().unwrap();
    core.wait().unwrap();
}
