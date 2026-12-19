//! The GitHub connector against a REAL loopback HTTP server (ADR-045): nothing is sent unless the connector is registered
//! AND enabled, foreign repositories and secrets never leave, writes carry exactly the approved fields, repositories are
//! private by default, and the token file must be private.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    ApproveRequest, ExecuteRequest, ProposeRequest, ReadyRequest, ToolArg,
    health_service_client::HealthServiceClient, tool_service_client::ToolServiceClient,
};
use jarvis_core::Daemon;
use jarvis_core::github::{Github, NOTICE, PURPOSE};
use jarvis_domain::{Clock, DataClass, Effect};
use jarvis_store::{PrincipalKind, Store, notice_digest};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UnixStream};
use tonic::Code;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

struct Real;
impl Clock for Real {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

const TOKEN: &str = "ghp_TESTTOKENTESTTOKEN1234";

/// One request as the server saw it.
#[derive(Clone, Debug)]
struct Seen {
    line: String,
    auth: String,
    body: String,
}

async fn server() -> (u16, Arc<Mutex<Vec<Seen>>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s2 = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = l.accept().await else {
                return;
            };
            let s3 = s2.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 2048];
                let head_end = loop {
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                    match c.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                };
                let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                let len: usize = head
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse().unwrap())
                    })
                    .unwrap_or(0);
                while buf.len() < head_end + len {
                    match c.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let line = head.lines().next().unwrap_or_default().to_owned();
                let auth = head
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
                    .unwrap_or_default()
                    .to_owned();
                let body = String::from_utf8_lossy(&buf[head_end..]).into_owned();
                let (status, reply) = if line.starts_with("GET /user/repos") {
                    (200, r#"[{"full_name":"me/alpha","private":true},{"full_name":"me/beta","private":false}]"#.to_owned())
                } else if line.starts_with("GET /repos/me/alpha/issues") {
                    (200, r#"[{"number":4,"title":"Bug"},{"number":5,"title":"PR","pull_request":{}}]"#.to_owned())
                } else if line.starts_with("PATCH /repos/me/alpha/issues/4") {
                    (
                        200,
                        r#"{"state":"closed","html_url":"https://github.com/me/alpha/issues/4"}"#
                            .to_owned(),
                    )
                } else if line.starts_with("PATCH /repos/me/alpha/pulls/7") {
                    (
                        200,
                        r#"{"state":"open","html_url":"https://github.com/me/alpha/pull/7"}"#
                            .to_owned(),
                    )
                } else if line.starts_with("PUT /repos/me/alpha/pulls/7/merge") {
                    (200, r#"{"merged":true}"#.to_owned())
                } else if line.starts_with("PUT /repos/me/alpha/pulls/8/merge") {
                    (405, "{}".to_owned())
                } else if line.starts_with("POST /user/repos") {
                    (
                        201,
                        r#"{"html_url":"https://github.com/me/nuovo"}"#.to_owned(),
                    )
                } else if line.starts_with("POST /repos/me/alpha/issues/4/comments") {
                    (
                        201,
                        r#"{"html_url":"https://github.com/me/alpha/issues/4#c1"}"#.to_owned(),
                    )
                } else {
                    (404, "{}".to_owned())
                };
                s3.lock().unwrap().push(Seen { line, auth, body });
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                let _ = c.write_all(reply.as_bytes()).await;
            });
        }
    });
    (port, seen)
}

async fn boot(port: u16, enable: bool) -> (Cluster, Arc<Daemon>) {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 8).unwrap();
    let daemon = Daemon::new(store.clone(), Arc::new(Real), None);
    daemon.start().await.unwrap();
    let now = OffsetDateTime::now_utc();
    store
        .register_principal("owner", PrincipalKind::OwnerDevice, now)
        .await
        .unwrap();
    let id = store
        .register_connector(
            "127.0.0.1",
            port,
            &[PURPOSE],
            DataClass::Internal,
            NOTICE,
            now,
        )
        .await
        .unwrap();
    if enable {
        store
            .enable_connector(id, notice_digest(NOTICE), "owner", now)
            .await
            .unwrap();
    }
    assert!(
        daemon.set_github(Github::with_endpoint(TOKEN, "me", "127.0.0.1", port, false).unwrap())
    );
    (cl, daemon)
}

fn a(p: &[(&str, &str)]) -> Vec<(String, String)> {
    p.iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_disabled_connector_sends_nothing() {
    let (port, seen) = server().await;
    let (_cl, d) = boot(port, false).await;
    assert_eq!(
        d.github_read("github.repos.list", &[]).await,
        Err("egress_denied")
    );
    assert_eq!(
        d.github_write(
            "github.issue.close",
            &a(&[("repo", "me/alpha"), ("number", "4")])
        )
        .await,
        Err((false, "egress_denied"))
    );
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn reads_use_the_token_and_only_the_owners_repositories() {
    let (port, seen) = server().await;
    let (_cl, d) = boot(port, true).await;
    let text = d.github_read("github.repos.list", &[]).await.unwrap();
    assert!(
        text.contains("me/alpha (privato)") && text.contains("me/beta (pubblico)"),
        "{text}"
    );
    let issues = d
        .github_read("github.issues.list", &a(&[("repo", "me/alpha")]))
        .await
        .unwrap();
    assert_eq!(
        issues, "Issue aperte:\n#4 Bug",
        "pull requests are not issues"
    );
    {
        let s = seen.lock().unwrap();
        assert_eq!(s.len(), 2);
        assert!(
            s.iter()
                .all(|r| r.auth == format!("Authorization: Bearer {TOKEN}")),
            "{s:?}"
        );
    }
    // A repository of somebody else is refused before the network.
    assert_eq!(
        d.github_read("github.issues.list", &a(&[("repo", "evil/x")]))
            .await,
        Err("invalid_arguments")
    );
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bare_repository_name_means_one_of_the_owners() {
    let (port, seen) = server().await;
    let (_cl, d) = boot(port, true).await;
    let text = d
        .github_read_named("github.issues.list", "alpha")
        .await
        .unwrap();
    assert_eq!(text, "Issue aperte:\n#4 Bug");
    assert!(
        seen.lock().unwrap()[0]
            .line
            .starts_with("GET /repos/me/alpha/issues")
    );
    assert_eq!(
        d.github_read_named("github.issues.list", "evil/alpha")
            .await,
        Err("invalid_arguments")
    );
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn writes_carry_exactly_the_approved_fields_and_repositories_are_private_by_default() {
    let (port, seen) = server().await;
    let (_cl, d) = boot(port, true).await;

    let out = d
        .github_write(
            "github.repo.create",
            &a(&[("name", "nuovo"), ("description", "prova")]),
        )
        .await
        .unwrap();
    assert_eq!(out, "Repository creato: https://github.com/me/nuovo");
    let out = d
        .github_write(
            "github.issue.close",
            &a(&[("repo", "me/alpha"), ("number", "4")]),
        )
        .await
        .unwrap();
    assert_eq!(out, "Chiusa: https://github.com/me/alpha/issues/4");
    let out = d
        .github_write(
            "github.issue.comment",
            &a(&[
                ("repo", "me/alpha"),
                ("number", "4"),
                ("body", "Risolta nel commit."),
            ]),
        )
        .await
        .unwrap();
    assert!(
        out.starts_with("Commento pubblicato: https://github.com/me/alpha/issues/4"),
        "{out}"
    );
    // The server says the pull request is still open: the claim of success is not made.
    assert_eq!(
        d.github_write(
            "github.pull.close",
            &a(&[("repo", "me/alpha"), ("number", "7")])
        )
        .await,
        Err((true, "state_not_confirmed"))
    );

    let merge = a(&[("repo", "me/alpha"), ("number", "7"), ("method", "squash")]);
    assert_eq!(
        d.github_write("github.pull.merge", &merge).await.unwrap(),
        "Pull request me/alpha#7 unita."
    );
    let blocked = a(&[("repo", "me/alpha"), ("number", "8")]);
    assert_eq!(
        d.github_write("github.pull.merge", &blocked).await,
        Err((false, "github_not_mergeable"))
    );
    let s = seen.lock().unwrap().clone();
    let merged: serde_json::Value = serde_json::from_str(&s[s.len() - 2].body).unwrap();
    assert_eq!(merged["merge_method"], "squash");
    let create: serde_json::Value = serde_json::from_str(&s[0].body).unwrap();
    assert_eq!(s[0].line, "POST /user/repos HTTP/1.1");
    assert_eq!(
        create["private"], true,
        "private unless the owner chose public"
    );
    assert_eq!(create["name"], "nuovo");
    let close: serde_json::Value = serde_json::from_str(&s[1].body).unwrap();
    assert_eq!(s[1].line, "PATCH /repos/me/alpha/issues/4 HTTP/1.1");
    assert_eq!(close["state"], "closed");
    assert!(s.iter().all(|r| r.auth.ends_with(TOKEN)));
}

#[tokio::test(flavor = "multi_thread")]
async fn secrets_numbers_and_foreign_repositories_never_leave() {
    let (port, seen) = server().await;
    let (_cl, d) = boot(port, true).await;
    let secret = "usa la chiave ghp_abcdefghijklmnopqrstuvwxyz0123456789 per entrare";
    let r = d
        .github_write(
            "github.issue.comment",
            &a(&[("repo", "me/alpha"), ("number", "4"), ("body", secret)]),
        )
        .await;
    assert!(
        matches!(r, Err((false, "egress_denied" | "text_would_be_redacted"))),
        "{r:?}"
    );
    for bad in [
        (
            "github.issue.close",
            a(&[("repo", "evil/x"), ("number", "4")]),
        ),
        (
            "github.issue.close",
            a(&[("repo", "me/alpha"), ("number", "4/../../x")]),
        ),
        ("github.repo.delete", a(&[("repo", "me/alpha")])),
        ("github.repo.create", a(&[("name", "../x")])),
        (
            "github.repo.create",
            a(&[("name", "ok"), ("visibility", "internal")]),
        ),
    ] {
        assert_eq!(
            d.github_write(bad.0, &bad.1).await,
            Err((false, "invalid_arguments")),
            "{bad:?}"
        );
    }
    assert!(
        seen.lock().unwrap().is_empty(),
        "{:?}",
        seen.lock().unwrap()
    );
}

#[test]
fn the_token_file_must_be_private_and_the_token_never_prints() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("jarvis-gh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("token");
    std::fs::write(&f, format!("{TOKEN}\n")).unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(Github::from_file(&f, "me").is_err(), "readable by others");
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
    let g = Github::from_file(&f, "me").unwrap();
    assert!(!format!("{g:?}").contains(TOKEN));
    assert!(Github::from_file(&f, "-bad-").is_err());
    std::fs::remove_dir_all(&dir).unwrap();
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
async fn a_github_write_runs_only_after_the_owner_approves_those_exact_fields() {
    use std::os::unix::fs::PermissionsExt;
    let (gh_port, seen) = server().await;
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    let token = cl.dir().join("gh-token");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(&token, TOKEN).unwrap();
    std::fs::set_permissions(&token, std::fs::Permissions::from_mode(0o600)).unwrap();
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
    for action in [
        "tool.github.issue.close",
        "tool.github.repos.list",
        "tool.approve",
    ] {
        store
            .add_rule("owner", action, Effect::Allow, t)
            .await
            .unwrap();
    }
    let id = store
        .register_connector(
            "127.0.0.1",
            gh_port,
            &[PURPOSE],
            DataClass::Internal,
            NOTICE,
            t,
        )
        .await
        .unwrap();
    store
        .enable_connector(id, notice_digest(NOTICE), "owner", t)
        .await
        .unwrap();
    let mut core = Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
        .arg("--socket")
        .arg(&sock)
        .arg("--pg-socket-dir")
        .arg(cl.dir())
        .args(["--pg-user", "jarvis", "--lease-ttl-secs", "3"])
        .arg("--key-file")
        .arg(&keys)
        .arg("--workspace-root")
        .arg(&ws)
        .arg("--github-token-file")
        .arg(&token)
        .args([
            "--github-user",
            "me",
            "--github-test-port",
            &gh_port.to_string(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut tools = ToolServiceClient::new(connect(&sock).await);
    let args = |v: &[(&str, &str)]| -> Vec<ToolArg> {
        v.iter()
            .map(|(n, x)| ToolArg {
                name: (*n).into(),
                value: (*x).into(),
            })
            .collect()
    };
    let propose = |tool: &str, v: &[(&str, &str)]| ProposeRequest {
        principal_id: "owner".into(),
        tool: tool.into(),
        args: args(v),
        device_id: String::new(),
    };

    // A repository that is not the owner's is refused before the owner is even asked.
    let foreign = propose("github.issue.close", &[("repo", "evil/x"), ("number", "4")]);
    assert_eq!(
        tools.propose(foreign).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    // The owner holds no grant for a write tool they were not given.
    let ungranted = propose("github.repo.create", &[("name", "x")]);
    assert!(tools.propose(ungranted).await.is_err());

    // A read needs no approval.
    let p = tools
        .propose(propose("github.repos.list", &[]))
        .await
        .unwrap()
        .into_inner();
    assert!(!p.requires_approval, "{p:?}");

    // The close is proposed, shown, approved, executed once.
    let close = [("repo", "me/alpha"), ("number", "4")];
    let p = tools
        .propose(propose("github.issue.close", &close))
        .await
        .unwrap()
        .into_inner();
    assert!(p.requires_approval && p.state == "WAITING_APPROVAL" && p.risk == "high");
    assert!(p.diff.contains("me/alpha#4"), "{}", p.diff);
    assert!(seen.lock().unwrap().is_empty(), "a proposal sends nothing");
    let none = ExecuteRequest {
        principal_id: "owner".into(),
        run_id: p.run_id.clone(),
        approval_id: String::new(),
        nonce: String::new(),
    };
    assert_eq!(
        tools.execute(none).await.unwrap_err().code(),
        Code::PermissionDenied
    );
    assert!(seen.lock().unwrap().is_empty());
    let ap = tools
        .approve(ApproveRequest {
            principal_id: "owner".into(),
            run_id: p.run_id.clone(),
        })
        .await
        .unwrap()
        .into_inner();
    let go = ExecuteRequest {
        principal_id: "owner".into(),
        run_id: p.run_id.clone(),
        approval_id: ap.approval_id.clone(),
        nonce: ap.nonce.clone(),
    };
    let r = tools.execute(go.clone()).await.unwrap().into_inner();
    assert_eq!(r.state, "SUCCEEDED", "{r:?}");
    assert_eq!(r.output, "Chiusa: https://github.com/me/alpha/issues/4");
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert_eq!(
        seen.lock().unwrap()[0].line,
        "PATCH /repos/me/alpha/issues/4 HTTP/1.1"
    );
    // The approval was consumed.
    assert!(tools.execute(go).await.is_err());
    assert_eq!(seen.lock().unwrap().len(), 1);
    let _ = core.kill();
    let _ = core.wait();
}
