//! Goals, automations, kill switch, audit and devices through the real Core, real gRPC and PostgreSQL.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    AddTriggerRequest, AttestRequest, AuditRequest, AutonomyRequest, AutonomySwitchRequest,
    CreateGoalRequest, DevicesRequest, ListGoalsRequest, ListTriggersRequest, MoveGoalRequest,
    ReadyRequest, SetTriggerRequest, automation_service_client::AutomationServiceClient,
    health_service_client::HealthServiceClient, security_service_client::SecurityServiceClient,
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
        .args(["--pg-user", "jarvis", "--owner-principal", "owner"])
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
