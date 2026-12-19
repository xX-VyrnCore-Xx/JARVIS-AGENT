//! The owner reviews the built-in sub-agents through the real Core, real gRPC and PostgreSQL: every agent starts PROPOSED,
//! an approval must name the reviewed digest, a revoke ends it, and nothing but the owner can decide.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    DecideAgentRequest, ListAgentsRequest, ReadyRequest, agent_service_client::AgentServiceClient,
    health_service_client::HealthServiceClient,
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
async fn the_owner_approves_a_reviewed_digest_and_can_revoke() {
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
    let mut c = AgentServiceClient::new(connect(&sock).await);
    let list = |p: &str| ListAgentsRequest {
        principal_id: p.into(),
    };

    let all = c.list(list("owner")).await.unwrap().into_inner().agents;
    let ids: Vec<&str> = all.iter().map(|a| a.agent_id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "clerk",
            "coder",
            "devops",
            "forecaster",
            "gardener",
            "keeper",
            "orchestrator",
            "reader",
            "scout",
            "scribe",
            "secretary"
        ]
    );
    assert!(
        all.iter()
            .all(|a| a.state == "PROPOSED" && a.version == 1 && a.digest.len() == 64)
    );
    let scout = all.iter().find(|a| a.agent_id == "scout").unwrap();
    assert_eq!(scout.tools, ["fs.list", "fs.stat", "fs.tree", "fs.search"]);
    assert_eq!(scout.supervisor, "orchestrator");

    // Not the owner: refused, and the state does not move.
    assert_eq!(
        c.list(list("stranger")).await.unwrap_err().code(),
        Code::PermissionDenied
    );
    let decide = |digest: &str, decision: &str| DecideAgentRequest {
        principal_id: "owner".into(),
        agent_id: "scout".into(),
        version: 1,
        reviewed_digest: digest.into(),
        decision: decision.into(),
    };
    // A digest the owner did not review is refused.
    assert_eq!(
        c.decide(decide(&"0".repeat(64), "approve"))
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
    assert_eq!(
        c.decide(decide(&scout.digest, "maybe"))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    assert_eq!(
        c.decide(decide(&scout.digest, "approve"))
            .await
            .unwrap()
            .into_inner()
            .state,
        "APPROVED"
    );
    let now = c.list(list("owner")).await.unwrap().into_inner().agents;
    assert_eq!(now.iter().filter(|a| a.state == "APPROVED").count(), 1);
    assert_eq!(
        c.decide(decide(&scout.digest, "revoke"))
            .await
            .unwrap()
            .into_inner()
            .state,
        "REVOKED"
    );
    // A decided version cannot be approved again: a change needs a new version.
    assert_eq!(
        c.decide(decide(&scout.digest, "approve"))
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
    let _ = core.kill();
    let _ = core.wait();
}
