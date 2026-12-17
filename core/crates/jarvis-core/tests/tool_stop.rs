//! Suspension and emergency stop against tool runs (REQ-EXS-004): no new dispatch while suspended or
//! stopping, in-flight effects reported as unknown, and settled by observation at the next start.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    ControlAction, ControlRequest, ProposeRequest, ReadyRequest, ToolArg,
    control_service_client::ControlServiceClient, health_service_client::HealthServiceClient,
    tool_service_client::ToolServiceClient,
};
use jarvis_domain::Effect;
use jarvis_domain::tool::sha256_hex;
use jarvis_store::{NewRun, PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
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
        .args(["--pg-user", "jarvis", "--lease-ttl-secs", "3"])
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

fn read_req(path: &str) -> ProposeRequest {
    ProposeRequest {
        principal_id: "owner".into(),
        tool: "fs.read".into(),
        args: vec![ToolArg {
            name: "path".into(),
            value: path.into(),
        }],
        device_id: String::new(),
    }
}

fn control(action: ControlAction) -> ControlRequest {
    ControlRequest {
        action: action as i32,
        principal_id: String::new(),
        reason: "test".into(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn suspension_and_emergency_stop_block_dispatch_and_report_unknown_effects() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("a.txt"), "approved\n").unwrap();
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
    for a in ["tool.fs.read", "tool.fs.write"] {
        store.add_rule("owner", a, Effect::Allow, t).await.unwrap();
    }
    let mut core = spawn_core(&cl, &sock, &keys, &ws);
    let ch = connect(&sock).await;
    let (mut tools, mut ctl) = (
        ToolServiceClient::new(ch.clone()),
        ControlServiceClient::new(ch),
    );
    tools.propose(read_req("a.txt")).await.unwrap();

    // Suspended: no new tool dispatch; resumed: it works again.
    ctl.apply(control(ControlAction::Suspend)).await.unwrap();
    assert_eq!(
        tools.propose(read_req("a.txt")).await.unwrap_err().code(),
        Code::Unavailable
    );
    ctl.apply(control(ControlAction::Resume)).await.unwrap();
    tools.propose(read_req("a.txt")).await.unwrap();

    // Two writes are mid-effect when the owner stops everything: one whose file already has the
    // approved content, one whose file never changed.
    let mk = |target: &str, content: &str| NewRun {
        principal: "owner",
        tool: "fs.write",
        target: Box::leak(target.to_owned().into_boxed_str()),
        params_digest: [3; 32],
        risk: "medium",
        expect_sha256: Some(Box::leak(sha256_hex(content.as_bytes()).into_boxed_str())),
        state: "READY",
    };
    let landed = store
        .create_tool_run(&mk("a.txt", "approved\n"), t)
        .await
        .unwrap();
    let missed = store
        .create_tool_run(&mk("b.txt", "never\n"), t)
        .await
        .unwrap();
    for r in [landed, missed] {
        store
            .transition_tool_run(r, "READY", "RUNNING", None, None, t)
            .await
            .unwrap();
    }
    let r = ctl
        .apply(control(ControlAction::EmergencyStop))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        r.unknown_effects, 2,
        "the stop reports what it cannot vouch for"
    );
    for run in [landed, missed] {
        assert_eq!(
            store.get_tool_run(run).await.unwrap().unwrap().state,
            "UNKNOWN_EFFECT"
        );
    }
    assert!(
        tools.propose(read_req("a.txt")).await.is_err(),
        "no new dispatch after the stop"
    );
    let _ = core.wait();

    // The next start settles each unknown effect by observing the file system, never by guessing.
    let mut core = spawn_core(&cl, &sock, &keys, &ws);
    connect(&sock).await;
    assert_eq!(
        store.get_tool_run(landed).await.unwrap().unwrap().state,
        "SUCCEEDED"
    );
    assert_eq!(
        store.get_tool_run(missed).await.unwrap().unwrap().state,
        "FAILED"
    );
    assert!(!ws.join("b.txt").exists(), "nothing was re-applied");
    core.kill().unwrap();
    core.wait().unwrap();
}
