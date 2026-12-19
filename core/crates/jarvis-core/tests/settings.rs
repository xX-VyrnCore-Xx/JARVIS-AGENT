//! Settings requests from a paired device (ADR-048) through the real Core: they are validated, left as owner-only files in the
//! inbox for the host app, never applied by the Core, and no response carries a token.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    ReadyRequest, SettingsChangeRequest, SettingsGetRequest,
    health_service_client::HealthServiceClient, settings_service_client::SettingsServiceClient,
};
use jarvis_testkit::Cluster;
use tokio::net::UnixStream;
use tonic::Code;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

fn spawn_core(cl: &Cluster, sock: &Path, keys: &Path, ws: &Path, inbox: &Path) -> Child {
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
        .arg("--settings-inbox")
        .arg(inbox)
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
async fn settings_requests_wait_in_an_owner_only_inbox_and_nothing_is_applied() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    let inbox = cl.dir().join("inbox");
    std::fs::create_dir_all(&ws).unwrap();
    assert!(
        Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
            .arg("init-keys")
            .arg(&keys)
            .status()
            .unwrap()
            .success()
    );
    let mut core = spawn_core(&cl, &sock, &keys, &ws, &inbox);
    let mut c = SettingsServiceClient::new(connect(&sock).await);
    let get = SettingsGetRequest {
        principal_id: "owner".into(),
    };
    let tg = |token: &str| SettingsChangeRequest {
        principal_id: "owner".into(),
        kind: "telegram".into(),
        token: token.into(),
        telegram_ids: "12345".into(),
        enabled: true,
        ..Default::default()
    };

    // Nothing published yet: the snapshot says so instead of inventing values.
    let snap = c.get(get.clone()).await.unwrap().into_inner();
    assert!(!snap.published);
    assert_eq!(snap.pending_requests, 0);

    // A bad request is refused before anything is written.
    let bad = SettingsChangeRequest {
        principal_id: "owner".into(),
        kind: "workspace".into(),
        workspace: "../escape".into(),
        ..Default::default()
    };
    assert_eq!(
        c.request(bad).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    assert_eq!(
        c.request(tg("a\nb")).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    // Another principal is not the owner.
    let mut other = tg("x");
    other.principal_id = "someone-else".into();
    assert!(c.request(other).await.is_err());
    assert_eq!(
        std::fs::read_dir(inbox.join("requests")).unwrap().count(),
        0
    );

    // A good request waits for the owner: a private file, an honest status, and the secret is not echoed back.
    let secret = "123456789:SECRET-TOKEN-VALUE-0123456789abcdef";
    let r = c.request(tg(secret)).await.unwrap().into_inner();
    assert_eq!(r.status, "pending_owner_approval");
    let file = inbox
        .join("requests")
        .join(format!("{}.json", r.request_id));
    assert!(file.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(&inbox).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    let snap = c.get(get.clone()).await.unwrap().into_inner();
    assert_eq!(snap.pending_requests, 1);
    assert!(!format!("{snap:?}").contains("SECRET-TOKEN"));
    assert!(!snap.telegram_active, "the Core applies nothing");

    // What the host app publishes is what the device reads (no token in it).
    std::fs::write(
        inbox.join("state.json"),
        r#"{"workspace":"/Users/me/Progetti","telegram_active":true,"telegram_has_token":true,"telegram_ids":"12345","github_user":"me"}"#,
    )
    .unwrap();
    let snap = c.get(get).await.unwrap().into_inner();
    assert!(snap.published && snap.telegram_active && snap.telegram_has_token);
    assert_eq!(snap.workspace, "/Users/me/Progetti");
    assert_eq!(snap.github_user, "me");

    // The inbox is bounded.
    for _ in 0..7 {
        c.request(tg("t")).await.unwrap();
    }
    assert_eq!(
        c.request(tg("t")).await.unwrap_err().code(),
        Code::ResourceExhausted
    );

    core.kill().unwrap();
    let _ = core.wait();
}
