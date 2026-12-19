//! M06 acceptance for the Google connector lifecycle through the real `jarvis-core` binary, real
//! gRPC and real PostgreSQL (REQ-GOOG-101..104, REQ-INTG-001, REQ-INTG-002, REQ-INTG-005,
//! REQ-CONN-003).
//!
//! TEST ENVIRONMENT: Google is replaced by a scripted loopback token endpoint (`Fake`), reached
//! through the Core's `--oauth-token-endpoint` test seam. Nothing here talks to Google and nothing here
//! proves a real sign-in: that needs the owner's Google Cloud project and a test account.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::VecDeque;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    ApproveRequest, BeginAuthRequest, CheckCallRequest, ConnectorStatus, ConnectorStatusRequest,
    DisconnectRequest, ExecuteRequest, ImportClientRequest, ProposeRequest, ReadRequest,
    ReadyRequest, RefreshRequest, ToolArg, connector_service_client::ConnectorServiceClient,
    health_service_client::HealthServiceClient, tool_service_client::ToolServiceClient,
};
use jarvis_domain::Effect;
use jarvis_domain::oauth::b64url;
use jarvis_store::{PrincipalKind, Store};
use jarvis_testkit::Cluster;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UnixStream};
use tonic::Code;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

const SECRET: &str = "TEST-ONLY-CLIENT-SECRET-9f3a";
const GMAIL: &str = "https://www.googleapis.com/auth/gmail.readonly";
const CAL_READ: &str = "https://www.googleapis.com/auth/calendar.readonly";
const CAL_WRITE: &str = "https://www.googleapis.com/auth/calendar.events";
const GMAIL_COMPOSE: &str = "https://www.googleapis.com/auth/gmail.compose";

fn client_json() -> String {
    format!(
        r#"{{"installed":{{"client_id":"123-test.apps.googleusercontent.com","project_id":"jarvis-test","auth_uri":"https://accounts.google.com/o/oauth2/auth","token_uri":"https://oauth2.googleapis.com/token","client_secret":"{SECRET}","redirect_uris":["http://localhost"]}}}}"#
    )
}

/// Scripted stand-in for Google's token endpoint. Marked as a test double on purpose.
#[derive(Clone, Default)]
struct Fake {
    script: Arc<Mutex<VecDeque<(u16, String)>>>,
    seen: Arc<Mutex<Vec<(String, String)>>>,
    /// `Authorization` header of every request that carried one.
    auth: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    async fn start(&self) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else {
                    return;
                };
                let me = me.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let (head_end, len) = loop {
                        let n = s.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buf[..p]).to_lowercase();
                            let len = head
                                .lines()
                                .find_map(|l| {
                                    l.strip_prefix("content-length:")
                                        .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                                })
                                .unwrap_or(0);
                            break (p + 4, len);
                        }
                    };
                    while buf.len() < head_end + len {
                        let n = s.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    let path = text
                        .lines()
                        .next()
                        .unwrap_or("")
                        .split(' ')
                        .nth(1)
                        .unwrap_or("")
                        .to_owned();
                    if let Some(a) = text
                        .lines()
                        .find(|l| l.to_lowercase().starts_with("authorization:"))
                    {
                        me.auth.lock().unwrap().push(a.to_owned());
                    }
                    me.seen
                        .lock()
                        .unwrap()
                        .push((path.clone(), text[head_end.min(text.len())..].to_owned()));
                    let (status, body) = if path == "/revoke" {
                        (200, "{}".to_owned())
                    } else {
                        me.script
                            .lock()
                            .unwrap()
                            .pop_front()
                            .unwrap_or((500, "{}".into()))
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        port
    }

    fn queue(&self, status: u16, body: &str) {
        self.script
            .lock()
            .unwrap()
            .push_back((status, body.to_owned()));
    }

    fn token(&self, refresh: bool, scope: &str) {
        let r = if refresh {
            r#","refresh_token":"TEST-REFRESH-TOKEN-77""#
        } else {
            ""
        };
        self.queue(200, &format!(r#"{{"access_token":"TEST-ACCESS-TOKEN-55","expires_in":3599,"scope":"{scope}"{r}}}"#));
    }
}

fn spawn_core(
    cl: &Cluster,
    sock: &Path,
    keys: &Path,
    ws: &Path,
    token_port: u16,
    log: &Path,
) -> Child {
    spawn_core_with(cl, sock, keys, ws, token_port, log, &[])
}

fn spawn_core_with(
    cl: &Cluster,
    sock: &Path,
    keys: &Path,
    ws: &Path,
    token_port: u16,
    log: &Path,
    extra: &[&str],
) -> Child {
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
        .arg("--oauth-token-endpoint")
        .arg(format!("http://127.0.0.1:{token_port}/token"))
        .args(extra)
        .stdout(Stdio::from(std::fs::File::create(log).unwrap()))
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

async fn state(c: &mut ConnectorServiceClient<Channel>, p: &str) -> ConnectorStatus {
    c.status(ConnectorStatusRequest {
        principal_id: p.into(),
    })
    .await
    .unwrap()
    .into_inner()
    .connectors
    .remove(0)
}

async fn wait_state(c: &mut ConnectorServiceClient<Channel>, want: &str) -> ConnectorStatus {
    let start = Instant::now();
    loop {
        let s = state(c, "owner").await;
        if s.state == want {
            return s;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "expected {want}, still {} ({})",
            s.state,
            s.detail
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn param(url: &str, k: &str) -> String {
    let q = url.split_once('?').unwrap().1;
    let v = q
        .split('&')
        .find_map(|kv| kv.strip_prefix(&format!("{k}=")))
        .unwrap();
    v.replace("%3A", ":").replace("%2F", "/")
}

/// The system browser's redirect, played by hand.
async fn redirect(url: &str, query: &str) -> Option<String> {
    let port: u16 = param(url, "redirect_uri")
        .rsplit(':')
        .next()
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.ok()?;
    s.write_all(format!("GET /cb?{query} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes())
        .await
        .ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).await.ok()?;
    Some(out)
}

#[tokio::test(flavor = "multi_thread")]
async fn google_connector_lifecycle_against_a_scripted_token_endpoint() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    let log = cl.dir().join("core.log");
    std::fs::create_dir_all(&ws).unwrap();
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
    for p in ["owner", "reader"] {
        store
            .register_principal(p, PrincipalKind::OwnerDevice, t)
            .await
            .unwrap();
    }
    for a in [
        "connector.import",
        "connector.auth",
        "connector.read",
        "connector.disconnect",
    ] {
        store.add_rule("owner", a, Effect::Allow, t).await.unwrap();
    }
    store
        .add_rule("reader", "connector.read", Effect::Allow, t)
        .await
        .unwrap();
    let fake = Fake::default();
    let port = fake.start().await;
    let lg = log.clone();
    std::panic::set_hook(Box::new(move |i| {
        eprintln!(
            "PANIC {i}\nCORE LOG:\n{}",
            std::fs::read_to_string(&lg).unwrap_or_default()
        )
    }));
    let mut core = spawn_core(&cl, &sock, &keys, &ws, port, &log);
    let mut c = ConnectorServiceClient::new(connect(&sock).await);
    let import = |p: &str, json: String| ImportClientRequest {
        principal_id: p.into(),
        provider: "google".into(),
        client_json: json,
    };

    // Nothing configured yet: status says so, authorization is refused.
    assert_eq!(state(&mut c, "owner").await.state, "UNCONFIGURED");
    let begin = |ops: &[&str]| BeginAuthRequest {
        principal_id: "owner".into(),
        provider: "google".into(),
        operations: ops.iter().map(|s| (*s).to_owned()).collect(),
    };
    assert_eq!(
        c.begin_auth(begin(&[])).await.unwrap_err().code(),
        Code::FailedPrecondition
    );

    // Import refusals: malformed, web, service account, injected host, wrong provider, no right. None echoes the file.
    for (name, bad) in [
        ("malformed", "{nope".to_owned()),
        ("web", client_json().replace("installed", "web")),
        ("service account", r#"{"type":"service_account","private_key":"-----BEGIN PRIVATE KEY-----","client_email":"x@y"}"#.to_owned()),
        ("host injection", client_json().replace("oauth2.googleapis.com", "evil.example")),
    ] {
        let e = c.import_client(import("owner", bad)).await.unwrap_err();
        assert_eq!(e.code(), Code::InvalidArgument, "{name}");
        assert!(!e.message().contains(SECRET) && !e.message().contains("PRIVATE KEY"), "{name}: {}", e.message());
    }
    let mut other = import("owner", client_json());
    other.provider = "dropbox".into();
    assert_eq!(
        c.import_client(other).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    assert_eq!(
        c.import_client(import("reader", client_json()))
            .await
            .unwrap_err()
            .code(),
        Code::PermissionDenied
    );
    assert_eq!(
        state(&mut c, "owner").await.state,
        "UNCONFIGURED",
        "refusals changed nothing"
    );

    // Import: sealed at rest, status shows a client and no secret anywhere.
    let s = c
        .import_client(import("owner", client_json()))
        .await
        .unwrap()
        .into_inner();
    assert_eq!((s.state.as_str(), s.has_client), ("DISCONNECTED", true));
    assert!(s.available_operations.is_empty());
    let (db, conn) = cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let hex = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    let raw: String = db
        .query_one(
            "select encode(client_sealed, 'hex') from core.connector_account",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert!(
        !raw.contains(&hex(SECRET)) && !raw.contains(&hex("123-test")),
        "the client file is sealed at rest"
    );

    // Authorization URL: S256, state, loopback redirect; the client secret never goes to the browser.
    let a1 = c.begin_auth(begin(&[])).await.unwrap().into_inner();
    assert!(
        a1.authorization_url
            .starts_with("https://accounts.google.com/o/oauth2/v2/auth?")
    );
    assert_eq!(
        param(&a1.authorization_url, "code_challenge_method"),
        "S256"
    );
    assert!(param(&a1.authorization_url, "redirect_uri").starts_with("http://127.0.0.1:"));
    assert!(!a1.authorization_url.contains(SECRET));
    assert_eq!(state(&mut c, "owner").await.state, "AUTHORIZING");

    // Forged callback, stray path: answered and ignored; the real attempt stays open.
    let page = redirect(&a1.authorization_url, "code=stolen&state=forged")
        .await
        .unwrap();
    assert!(page.contains("non valida"), "{page}");
    assert_eq!(state(&mut c, "owner").await.state, "AUTHORIZING");
    assert!(
        fake.seen.lock().unwrap().is_empty(),
        "a forged callback never reaches the token endpoint"
    );

    // Denied consent ends the attempt; the pending state cannot be completed afterwards.
    let a2 = c.begin_auth(begin(&[])).await.unwrap().into_inner();
    redirect(
        &a2.authorization_url,
        &format!(
            "error=access_denied&state={}",
            param(&a2.authorization_url, "state")
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        wait_state(&mut c, "DISCONNECTED").await.detail,
        "consent denied"
    );
    assert!(
        redirect(
            &a2.authorization_url,
            &format!("code=late&state={}", param(&a2.authorization_url, "state"))
        )
        .await
        .is_none_or(|p| !p.contains("ricevuta"))
    );
    assert!(fake.seen.lock().unwrap().is_empty());

    // Gmail read only: code exchanged with the PKCE verifier and the same loopback redirect.
    let a3 = c
        .begin_auth(begin(&["gmail.messages.list"]))
        .await
        .unwrap()
        .into_inner();
    fake.token(true, &format!("openid {GMAIL}"));
    let st3 = param(&a3.authorization_url, "state");
    let ok = redirect(&a3.authorization_url, &format!("code=THE-CODE&state={st3}"))
        .await
        .unwrap();
    assert!(ok.contains("ricevuta"));
    let s = wait_state(&mut c, "CONNECTED").await;
    assert_eq!(s.available_operations, ["gmail.messages.list"]);
    assert!(s.missing_scopes.is_empty() && s.scope_revision >= 1);
    {
        let seen = fake.seen.lock().unwrap();
        let (path, form) = &seen[0];
        assert_eq!(path, "/token");
        assert!(
            form.contains("grant_type=authorization_code")
                && form.contains("code=THE-CODE")
                && form.contains(&format!("client_secret={SECRET}"))
        );
        let verifier = form
            .split('&')
            .find_map(|kv| kv.strip_prefix("code_verifier="))
            .unwrap();
        assert_eq!(
            b64url(&Sha256::digest(verifier.as_bytes())),
            param(&a3.authorization_url, "code_challenge"),
            "PKCE S256 binds the exchange to the URL"
        );
        assert!(form.contains(&format!(
                "redirect_uri=http%3A%2F%2F127.0.0.1%3A{}",
                param(&a3.authorization_url, "redirect_uri")
                    .rsplit(':')
                    .next()
                    .unwrap()
                    .trim_end_matches("/cb")
            )));
    }
    // A completed state cannot be replayed: the listener is gone.
    assert!(
        redirect(&a3.authorization_url, &format!("code=THE-CODE&state={st3}"))
            .await
            .is_none()
    );

    // CheckCall: only verified operations, declared endpoints, granted scopes.
    let call = |op: &str, host: &str, path: &str| CheckCallRequest {
        principal_id: "owner".into(),
        provider: "google".into(),
        operation: op.into(),
        host: host.into(),
        path: path.into(),
    };
    assert!(
        c.check_call(call(
            "gmail.messages.list",
            "gmail.googleapis.com",
            "/gmail/v1/users/me/messages"
        ))
        .await
        .unwrap()
        .into_inner()
        .allowed
    );
    let denied = c
        .check_call(call(
            "calendar.events.insert",
            "www.googleapis.com",
            "/calendar/v3/calendars/primary/events",
        ))
        .await
        .unwrap()
        .into_inner();
    assert!(
        !denied.allowed && denied.reason.contains("scope"),
        "{}",
        denied.reason
    );
    assert!(
        !c.check_call(call(
            "gmail.messages.list",
            "evil.example",
            "/gmail/v1/users/me/messages"
        ))
        .await
        .unwrap()
        .into_inner()
        .allowed
    );
    assert!(
        !c.check_call(call("gmail.messages.delete", "gmail.googleapis.com", "/x"))
            .await
            .unwrap()
            .into_inner()
            .allowed
    );

    // Reconnect with different scopes: a partial grant (calendar write denied) changes the revision and the tools.
    let rev1 = s.scope_revision;
    let a4 = c.begin_auth(begin(&[])).await.unwrap().into_inner();
    fake.token(true, &format!("openid {GMAIL} {CAL_READ}"));
    redirect(
        &a4.authorization_url,
        &format!("code=C4&state={}", param(&a4.authorization_url, "state")),
    )
    .await
    .unwrap();
    let s = wait_state(&mut c, "CONNECTED").await;
    assert_eq!(
        s.available_operations,
        ["gmail.messages.list", "calendar.events.list"]
    );
    assert_eq!(s.missing_scopes, [CAL_WRITE, GMAIL_COMPOSE]);
    assert!(
        s.scope_revision > rev1,
        "the revision moved with the scopes"
    );
    assert!(s.detail.contains("partial"));

    // Token lifecycle: quota, disabled API, expired and revoked grants; no tool is offered while unhealthy.
    let refresh = || RefreshRequest {
        principal_id: "owner".into(),
        provider: "google".into(),
    };
    fake.queue(429, "{}");
    let s = c.refresh(refresh()).await.unwrap().into_inner();
    assert_eq!(s.state, "DEGRADED");
    assert!(s.available_operations.is_empty() && s.detail.contains("rate"));
    assert!(
        !c.check_call(call(
            "gmail.messages.list",
            "gmail.googleapis.com",
            "/gmail/v1/users/me/messages"
        ))
        .await
        .unwrap()
        .into_inner()
        .allowed
    );
    fake.token(false, "");
    assert_eq!(
        c.refresh(refresh()).await.unwrap().into_inner().state,
        "CONNECTED"
    );
    fake.queue(
        403,
        r#"{"error":{"errors":[{"reason":"accessNotConfigured"}]}}"#,
    );
    let s = c.refresh(refresh()).await.unwrap().into_inner();
    assert_eq!(s.state, "DEGRADED");
    assert!(s.detail.contains("not enabled"));
    fake.queue(503, "{}");
    assert_eq!(
        c.refresh(refresh()).await.unwrap().into_inner().state,
        "DEGRADED",
        "an outage is never reported as success"
    );
    fake.token(false, "");
    assert_eq!(
        c.refresh(refresh()).await.unwrap().into_inner().state,
        "CONNECTED"
    );
    fake.queue(
        400,
        r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#,
    );
    let s = c.refresh(refresh()).await.unwrap().into_inner();
    assert_eq!(s.state, "REVOKED");
    assert!(s.granted_scopes.is_empty() && s.available_operations.is_empty());
    assert_eq!(
        c.refresh(refresh()).await.unwrap_err().code(),
        Code::FailedPrecondition,
        "no refresh without a grant"
    );
    let tokens_left: i64 = db
        .query_one(
            "select count(*) from core.connector_account where tokens_sealed is not null",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(tokens_left, 0, "a revoked grant leaves no tokens behind");

    // Reconnect after revocation works through the same flow.
    let a5 = c
        .begin_auth(begin(&["gmail.messages.list"]))
        .await
        .unwrap()
        .into_inner();
    fake.token(true, &format!("openid {GMAIL}"));
    redirect(
        &a5.authorization_url,
        &format!("code=C5&state={}", param(&a5.authorization_url, "state")),
    )
    .await
    .unwrap();
    wait_state(&mut c, "CONNECTED").await;

    // Disconnect: revoked at the provider, tokens gone; forgetting the client returns to UNCONFIGURED.
    let s = c
        .disconnect(DisconnectRequest {
            principal_id: "owner".into(),
            provider: "google".into(),
            forget_client: false,
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(s.state, "DISCONNECTED");
    assert!(s.has_client && s.detail.contains("revoked at the provider"));
    assert!(
        fake.seen
            .lock()
            .unwrap()
            .iter()
            .any(|(p, b)| p == "/revoke" && b.contains("token="))
    );
    assert_eq!(
        c.disconnect(DisconnectRequest {
            principal_id: "reader".into(),
            provider: "google".into(),
            forget_client: true
        })
        .await
        .unwrap_err()
        .code(),
        Code::PermissionDenied
    );
    let s = c
        .disconnect(DisconnectRequest {
            principal_id: "owner".into(),
            provider: "google".into(),
            forget_client: true,
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!((s.state.as_str(), s.has_client), ("UNCONFIGURED", false));

    // Nothing secret anywhere: audit chain, Core log, database columns.
    assert!(store.verify_audit(None).await.is_ok());
    let audit: String = db.query_one("select coalesce(string_agg(actor || action || subject || outcome, ' '), '') from security.audit_log", &[]).await.unwrap().get(0);
    core.kill().unwrap();
    core.wait().unwrap();
    let logs = std::fs::read_to_string(&log).unwrap();
    for needle in [
        SECRET,
        "TEST-REFRESH-TOKEN-77",
        "TEST-ACCESS-TOKEN-55",
        "THE-CODE",
    ] {
        assert!(
            !audit.contains(needle) && !logs.contains(needle),
            "{needle} leaked"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_duplicate_external_event_is_ingested_once_and_the_cursor_survives() {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 4).unwrap();
    store.migrate().await.unwrap();
    let t = OffsetDateTime::now_utc();
    store
        .register_principal("owner", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    assert!(
        store
            .sync_ingest("google", "owner", "gmail", "msg-1", "cursor-1", t)
            .await
            .unwrap()
    );
    assert!(
        !store
            .sync_ingest("google", "owner", "gmail", "msg-1", "cursor-OLD", t)
            .await
            .unwrap(),
        "redelivery is a duplicate"
    );
    assert_eq!(
        store
            .sync_cursor("google", "owner", "gmail")
            .await
            .unwrap()
            .as_deref(),
        Some("cursor-1"),
        "a duplicate does not move the cursor"
    );
    assert!(
        store
            .sync_ingest("google", "owner", "gmail", "msg-2", "cursor-2", t)
            .await
            .unwrap()
    );
    assert!(
        store
            .sync_ingest("google", "owner", "calendar", "evt-1", "c-1", t)
            .await
            .unwrap()
    );
    assert!(
        !store
            .sync_ingest("google", "owner", "calendar", "msg-1", "c-9", t)
            .await
            .unwrap(),
        "an id is unique per provider and owner"
    );
    let (db, conn) = cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let n: i64 = db
        .query_one("select count(*) from core.sync_event", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(n, 3);
}

/// The owner's own read of Gmail and Calendar, against the same scripted loopback double (it plays Google's token endpoint
/// and its two APIs). This proves routing, scopes, the bearer header and what is returned; it does not prove Google's real
/// answers, which needs the owner's Google Cloud project.
#[tokio::test(flavor = "multi_thread")]
async fn the_owner_reads_mail_and_events_only_for_granted_scopes() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    let log = cl.dir().join("core.log");
    std::fs::create_dir_all(&ws).unwrap();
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
    for a in [
        "connector.import",
        "connector.auth",
        "connector.read",
        "connector.disconnect",
    ] {
        store.add_rule("owner", a, Effect::Allow, t).await.unwrap();
    }
    let fake = Fake::default();
    let port = fake.start().await;
    let mut core = spawn_core_with(
        &cl,
        &sock,
        &keys,
        &ws,
        port,
        &log,
        &["--google-api-test-port", &port.to_string()],
    );
    let mut c = ConnectorServiceClient::new(connect(&sock).await);
    let read = |op: &str| ReadRequest {
        principal_id: "owner".into(),
        provider: "google".into(),
        operation: op.into(),
        limit: 3,
    };

    // Not connected: refused, nothing sent anywhere.
    assert_eq!(
        c.read(read("gmail.messages.list"))
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
    c.import_client(ImportClientRequest {
        principal_id: "owner".into(),
        provider: "google".into(),
        client_json: client_json(),
    })
    .await
    .unwrap();
    let a = c
        .begin_auth(BeginAuthRequest {
            principal_id: "owner".into(),
            provider: "google".into(),
            operations: vec!["gmail.messages.list".into()],
        })
        .await
        .unwrap()
        .into_inner();
    fake.token(true, &format!("openid {GMAIL}"));
    redirect(
        &a.authorization_url,
        &format!("code=C&state={}", param(&a.authorization_url, "state")),
    )
    .await
    .unwrap();
    wait_state(&mut c, "CONNECTED").await;

    // Gmail: one list call, then one metadata call per message; only headers and a short snippet come back.
    fake.queue(200, r#"{"messages":[{"id":"m1"},{"id":"m2"}]}"#);
    fake.queue(200, r#"{"snippet":"Ciao, ecco il file","payload":{"headers":[{"name":"Subject","value":"Contratto"},{"name":"From","value":"Anna <anna@example.test>"},{"name":"Date","value":"Tue, 15 Dec 2026 10:00:00 +0100"}]}}"#);
    fake.queue(
        200,
        r#"{"snippet":"","payload":{"headers":[{"name":"subject","value":"Fattura"}]}}"#,
    );
    let r = c
        .read(read("gmail.messages.list"))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(r.items.len(), 2);
    assert_eq!(
        (
            r.items[0].title.as_str(),
            r.items[0].subtitle.as_str(),
            r.items[0].detail.as_str()
        ),
        (
            "Contratto",
            "Anna <anna@example.test>",
            "Ciao, ecco il file"
        )
    );
    assert_eq!(r.items[1].title, "Fattura");
    {
        let seen = fake.seen.lock().unwrap();
        assert!(
            seen[1]
                .0
                .starts_with("/gmail/v1/users/me/messages?maxResults=3"),
            "{:?}",
            seen[1]
        );
        assert!(
            seen[2]
                .0
                .starts_with("/gmail/v1/users/me/messages/m1?format=metadata"),
            "{:?}",
            seen[2]
        );
    }
    assert!(
        fake.auth
            .lock()
            .unwrap()
            .iter()
            .any(|h| h.contains("Bearer TEST-ACCESS-TOKEN-55")),
        "the Core attaches the token itself"
    );

    // Calendar was never granted: refused before any request leaves the Core.
    let before = fake.seen.lock().unwrap().len();
    assert_eq!(
        c.read(read("calendar.events.list"))
            .await
            .unwrap_err()
            .code(),
        Code::PermissionDenied
    );
    assert_eq!(
        c.read(read("calendar.events.insert"))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    // (a write operation is not even a read: it is refused as unknown)
    assert_eq!(fake.seen.lock().unwrap().len(), before);

    // Granting Calendar later (a new sign-in) makes events readable: start time, title and place only.
    let a = c
        .begin_auth(BeginAuthRequest {
            principal_id: "owner".into(),
            provider: "google".into(),
            operations: vec!["gmail.messages.list".into(), "calendar.events.list".into()],
        })
        .await
        .unwrap()
        .into_inner();
    fake.token(true, &format!("openid {GMAIL} {CAL_READ}"));
    redirect(
        &a.authorization_url,
        &format!("code=C2&state={}", param(&a.authorization_url, "state")),
    )
    .await
    .unwrap();
    let s = wait_state(&mut c, "CONNECTED").await;
    assert!(
        s.available_operations
            .contains(&"calendar.events.list".to_owned()),
        "{s:?}"
    );
    fake.queue(200, r#"{"items":[{"summary":"Riunione","location":"Sala 2","start":{"dateTime":"2026-12-17T09:30:00+01:00"}},{"start":{"date":"2026-12-18"}}]}"#);
    let r = c
        .read(read("calendar.events.list"))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(r.items.len(), 2);
    assert_eq!(
        (
            r.items[0].title.as_str(),
            r.items[0].subtitle.as_str(),
            r.items[0].when.as_str()
        ),
        ("Riunione", "Sala 2", "2026-12-17T09:30:00+01:00")
    );
    assert_eq!(
        (r.items[1].title.as_str(), r.items[1].when.as_str()),
        ("(senza titolo)", "2026-12-18")
    );
    {
        let seen = fake.seen.lock().unwrap();
        let last = &seen[seen.len() - 1].0;
        assert!(last.starts_with("/calendar/v3/calendars/primary/events?maxResults=3&singleEvents=true&orderBy=startTime&timeMin=20"), "{last}");
    }

    // Google refusing the token moves the connector to a state that asks for a new sign-in.
    fake.queue(401, r#"{"error":{"status":"UNAUTHENTICATED"}}"#);
    assert_eq!(
        c.read(read("gmail.messages.list"))
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
    assert_ne!(state(&mut c, "owner").await.state, "CONNECTED");
    let _ = core.kill();
    let _ = core.wait();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_calendar_event_is_created_only_after_the_owner_approves_those_exact_fields() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    let log = cl.dir().join("core.log");
    std::fs::create_dir_all(&ws).unwrap();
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
    for a in [
        "connector.import",
        "connector.auth",
        "connector.read",
        "tool.calendar.event.create",
        "tool.approve",
    ] {
        store.add_rule("owner", a, Effect::Allow, t).await.unwrap();
    }
    let fake = Fake::default();
    let port = fake.start().await;
    let mut core = spawn_core_with(
        &cl,
        &sock,
        &keys,
        &ws,
        port,
        &log,
        &["--google-api-test-port", &port.to_string()],
    );
    let ch = connect(&sock).await;
    let mut c = ConnectorServiceClient::new(ch.clone());
    let mut tools = ToolServiceClient::new(ch);
    let args = |v: &[(&str, &str)]| -> Vec<ToolArg> {
        v.iter()
            .map(|(n, x)| ToolArg {
                name: (*n).into(),
                value: (*x).into(),
            })
            .collect()
    };
    let propose = |v: &[(&str, &str)]| ProposeRequest {
        principal_id: "owner".into(),
        tool: "calendar.event.create".into(),
        args: args(v),
        device_id: String::new(),
    };
    let event = [
        ("summary", "Cena con Anna"),
        ("start", "2026-12-20T20:00:00+01:00"),
        ("end", "2026-12-20T22:00:00+01:00"),
    ];

    // Connected with the read scope only: the write is refused by the Core before any request leaves.
    c.import_client(ImportClientRequest {
        principal_id: "owner".into(),
        provider: "google".into(),
        client_json: client_json(),
    })
    .await
    .unwrap();
    let a = c
        .begin_auth(BeginAuthRequest {
            principal_id: "owner".into(),
            provider: "google".into(),
            operations: vec!["calendar.events.list".into()],
        })
        .await
        .unwrap()
        .into_inner();
    fake.token(true, &format!("openid {CAL_READ}"));
    redirect(
        &a.authorization_url,
        &format!("code=C&state={}", param(&a.authorization_url, "state")),
    )
    .await
    .unwrap();
    wait_state(&mut c, "CONNECTED").await;
    let p = tools.propose(propose(&event)).await.unwrap().into_inner();
    assert!(p.requires_approval && p.state == "WAITING_APPROVAL");
    for line in [
        "Cena con Anna",
        "2026-12-20T20:00:00+01:00",
        "2026-12-20T22:00:00+01:00",
    ] {
        assert!(
            p.diff.contains(line),
            "the window shows every field: {}",
            p.diff
        );
    }
    let before = fake.seen.lock().unwrap().len();
    let ap = tools
        .approve(ApproveRequest {
            principal_id: "owner".into(),
            run_id: p.run_id.clone(),
        })
        .await
        .unwrap()
        .into_inner();
    let go = |run: &str, ap: &jarvis_contracts::v1::ApproveResponse| ExecuteRequest {
        principal_id: "owner".into(),
        run_id: run.into(),
        approval_id: ap.approval_id.clone(),
        nonce: ap.nonce.clone(),
    };
    let r = tools
        .execute(go(&p.run_id, &ap))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        (r.state.as_str(), r.detail.as_str()),
        ("FAILED", "calendar_write_not_granted")
    );
    assert_eq!(fake.seen.lock().unwrap().len(), before, "nothing was sent");

    // A new sign-in grants the write scope. Nothing is created by a proposal or by a bad approval.
    let a = c
        .begin_auth(BeginAuthRequest {
            principal_id: "owner".into(),
            provider: "google".into(),
            operations: vec![
                "calendar.events.list".into(),
                "calendar.events.insert".into(),
            ],
        })
        .await
        .unwrap()
        .into_inner();
    fake.token(true, &format!("openid {CAL_READ} {CAL_WRITE}"));
    redirect(
        &a.authorization_url,
        &format!("code=C2&state={}", param(&a.authorization_url, "state")),
    )
    .await
    .unwrap();
    wait_state(&mut c, "CONNECTED").await;

    // Invalid proposals never become runs.
    let bad = [
        ("summary", "x"),
        ("start", "2026-12-20T22:00:00+01:00"),
        ("end", "2026-12-20T20:00:00+01:00"),
    ];
    assert_eq!(
        tools.propose(propose(&bad)).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    let not_a_date = [("summary", "x"), ("start", "domani"), ("end", "dopodomani")];
    assert_eq!(
        tools
            .propose(propose(&not_a_date))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );

    let p = tools.propose(propose(&event)).await.unwrap().into_inner();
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
    let ap = tools
        .approve(ApproveRequest {
            principal_id: "owner".into(),
            run_id: p.run_id.clone(),
        })
        .await
        .unwrap()
        .into_inner();
    let before = fake.seen.lock().unwrap().len();
    fake.queue(200, r#"{"id":"ignored"}"#);
    let r = tools
        .execute(go(&p.run_id, &ap))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(r.state, "SUCCEEDED", "{r:?}");
    assert!(r.output.contains("Cena con Anna"), "{}", r.output);
    {
        let seen = fake.seen.lock().unwrap();
        assert_eq!(seen.len(), before + 1);
        let (path, body) = &seen[seen.len() - 1];
        assert_eq!(path, "/calendar/v3/calendars/primary/events");
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(v["summary"], "Cena con Anna");
        assert_eq!(v["start"]["dateTime"], "2026-12-20T20:00:00+01:00");
        assert_eq!(
            v["id"],
            p.run_id.replace('-', ""),
            "the id is derived from the run"
        );
    }
    // The approval was consumed: it cannot create the event a second time.
    assert!(tools.execute(go(&p.run_id, &ap)).await.is_err());
    assert_eq!(fake.seen.lock().unwrap().len(), before + 1);

    // Google saying the id exists means a previous attempt of this same approval did land: success, not a duplicate.
    let p = tools.propose(propose(&event)).await.unwrap().into_inner();
    let ap = tools
        .approve(ApproveRequest {
            principal_id: "owner".into(),
            run_id: p.run_id.clone(),
        })
        .await
        .unwrap()
        .into_inner();
    fake.queue(409, r#"{"error":{"code":409}}"#);
    let r = tools
        .execute(go(&p.run_id, &ap))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(r.state, "SUCCEEDED", "{r:?}");

    // A provider failure is reported as such and never as success.
    let p = tools.propose(propose(&event)).await.unwrap().into_inner();
    let ap = tools
        .approve(ApproveRequest {
            principal_id: "owner".into(),
            run_id: p.run_id.clone(),
        })
        .await
        .unwrap()
        .into_inner();
    fake.queue(503, "{}");
    let r = tools
        .execute(go(&p.run_id, &ap))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(r.state, "UNKNOWN_EFFECT", "{r:?}");
    let _ = core.kill();
    let _ = core.wait();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mail_draft_is_stored_only_after_approval_and_is_never_sent() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    let log = cl.dir().join("core.log");
    std::fs::create_dir_all(&ws).unwrap();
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
    for a in [
        "connector.import",
        "connector.auth",
        "connector.read",
        "tool.gmail.draft.create",
        "tool.approve",
    ] {
        store.add_rule("owner", a, Effect::Allow, t).await.unwrap();
    }
    let fake = Fake::default();
    let port = fake.start().await;
    let mut core = spawn_core_with(
        &cl,
        &sock,
        &keys,
        &ws,
        port,
        &log,
        &["--google-api-test-port", &port.to_string()],
    );
    let ch = connect(&sock).await;
    let mut c = ConnectorServiceClient::new(ch.clone());
    let mut tools = ToolServiceClient::new(ch);
    let propose = |v: &[(&str, &str)]| ProposeRequest {
        principal_id: "owner".into(),
        tool: "gmail.draft.create".into(),
        args: v
            .iter()
            .map(|(n, x)| ToolArg {
                name: (*n).into(),
                value: (*x).into(),
            })
            .collect(),
        device_id: String::new(),
    };
    let draft = [
        ("to", "anna@example.it"),
        ("subject", "Cena di sabato"),
        ("body", "Ciao Anna,\nci vediamo alle 20."),
    ];
    let approve = |run: &str| ApproveRequest {
        principal_id: "owner".into(),
        run_id: run.into(),
    };
    let go = |run: &str, ap: &jarvis_contracts::v1::ApproveResponse| ExecuteRequest {
        principal_id: "owner".into(),
        run_id: run.into(),
        approval_id: ap.approval_id.clone(),
        nonce: ap.nonce.clone(),
    };

    c.import_client(ImportClientRequest {
        principal_id: "owner".into(),
        provider: "google".into(),
        client_json: client_json(),
    })
    .await
    .unwrap();
    // Connected with the read scope only: the draft is refused by the Core before any request leaves.
    let a = c
        .begin_auth(BeginAuthRequest {
            principal_id: "owner".into(),
            provider: "google".into(),
            operations: vec!["gmail.messages.list".into()],
        })
        .await
        .unwrap()
        .into_inner();
    fake.token(true, &format!("openid {GMAIL}"));
    redirect(
        &a.authorization_url,
        &format!("code=C&state={}", param(&a.authorization_url, "state")),
    )
    .await
    .unwrap();
    wait_state(&mut c, "CONNECTED").await;
    let p = tools.propose(propose(&draft)).await.unwrap().into_inner();
    assert!(p.requires_approval && p.state == "WAITING_APPROVAL");
    for line in [
        "anna@example.it",
        "Cena di sabato",
        "ci vediamo alle 20.",
        "non viene inviata",
    ] {
        assert!(p.diff.contains(line), "{}", p.diff);
    }
    let before = fake.seen.lock().unwrap().len();
    let ap = tools
        .approve(approve(&p.run_id))
        .await
        .unwrap()
        .into_inner();
    let r = tools
        .execute(go(&p.run_id, &ap))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        (r.state.as_str(), r.detail.as_str()),
        ("FAILED", "mail_draft_not_granted")
    );
    assert_eq!(fake.seen.lock().unwrap().len(), before, "nothing was sent");

    // Granting the compose scope on a new sign-in.
    let a = c
        .begin_auth(BeginAuthRequest {
            principal_id: "owner".into(),
            provider: "google".into(),
            operations: vec!["gmail.messages.list".into(), "gmail.drafts.create".into()],
        })
        .await
        .unwrap()
        .into_inner();
    fake.token(true, &format!("openid {GMAIL} {GMAIL_COMPOSE}"));
    redirect(
        &a.authorization_url,
        &format!("code=C2&state={}", param(&a.authorization_url, "state")),
    )
    .await
    .unwrap();
    wait_state(&mut c, "CONNECTED").await;

    // A header smuggled through the subject or a list of recipients never becomes a run.
    for bad in [
        [
            ("to", "anna@example.it"),
            ("subject", "x\r\nBcc: spia@example.it"),
            ("body", "y"),
        ],
        [
            ("to", "a@example.it, b@example.it"),
            ("subject", "x"),
            ("body", "y"),
        ],
        [
            ("to", "Anna <anna@example.it>"),
            ("subject", "x"),
            ("body", "y"),
        ],
    ] {
        assert_eq!(
            tools.propose(propose(&bad)).await.unwrap_err().code(),
            Code::InvalidArgument,
            "{bad:?}"
        );
    }

    let p = tools.propose(propose(&draft)).await.unwrap().into_inner();
    let ap = tools
        .approve(approve(&p.run_id))
        .await
        .unwrap()
        .into_inner();
    let before = fake.seen.lock().unwrap().len();
    fake.queue(200, r#"{"id":"r-123","message":{"id":"m-1"}}"#);
    let r = tools
        .execute(go(&p.run_id, &ap))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(r.state, "SUCCEEDED", "{r:?}");
    assert!(r.output.contains("Non è stata inviata"), "{}", r.output);
    {
        let seen = fake.seen.lock().unwrap();
        assert_eq!(seen.len(), before + 1);
        let (path, body) = &seen[seen.len() - 1];
        assert_eq!(
            path, "/gmail/v1/users/me/drafts",
            "a draft is stored, never sent"
        );
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        let raw = v["message"]["raw"].as_str().unwrap();
        assert!(!raw.is_empty() && !raw.contains(['=', '+', '/']));
    }
    // The approval was consumed: it cannot store a second draft.
    assert!(tools.execute(go(&p.run_id, &ap)).await.is_err());
    assert_eq!(fake.seen.lock().unwrap().len(), before + 1);

    // A provider failure is reported as unconfirmed, and nothing is repeated.
    let p = tools.propose(propose(&draft)).await.unwrap().into_inner();
    let ap = tools
        .approve(approve(&p.run_id))
        .await
        .unwrap()
        .into_inner();
    let before = fake.seen.lock().unwrap().len();
    fake.queue(503, "{}");
    let r = tools
        .execute(go(&p.run_id, &ap))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(r.state, "UNKNOWN_EFFECT", "{r:?}");
    assert_eq!(fake.seen.lock().unwrap().len(), before + 1, "not retried");
    let _ = core.kill();
    let _ = core.wait();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_calendar_event_is_changed_or_deleted_only_when_exactly_one_matches_and_the_owner_approved()
 {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    let log = cl.dir().join("core.log");
    std::fs::create_dir_all(&ws).unwrap();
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
    for a in [
        "connector.import",
        "connector.auth",
        "connector.read",
        "tool.calendar.event.update",
        "tool.calendar.event.delete",
        "tool.approve",
    ] {
        store.add_rule("owner", a, Effect::Allow, t).await.unwrap();
    }
    let fake = Fake::default();
    let port = fake.start().await;
    let mut core = spawn_core_with(
        &cl,
        &sock,
        &keys,
        &ws,
        port,
        &log,
        &["--google-api-test-port", &port.to_string()],
    );
    let ch = connect(&sock).await;
    let mut c = ConnectorServiceClient::new(ch.clone());
    let mut tools = ToolServiceClient::new(ch);
    c.import_client(ImportClientRequest {
        principal_id: "owner".into(),
        provider: "google".into(),
        client_json: client_json(),
    })
    .await
    .unwrap();
    let a = c
        .begin_auth(BeginAuthRequest {
            principal_id: "owner".into(),
            provider: "google".into(),
            operations: vec![
                "calendar.events.list".into(),
                "calendar.events.insert".into(),
            ],
        })
        .await
        .unwrap()
        .into_inner();
    fake.token(true, &format!("openid {CAL_READ} {CAL_WRITE}"));
    redirect(
        &a.authorization_url,
        &format!("code=C&state={}", param(&a.authorization_url, "state")),
    )
    .await
    .unwrap();
    wait_state(&mut c, "CONNECTED").await;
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
    let ident = [
        ("summary", "Cena con Anna"),
        ("start", "2026-12-20T20:00:00+01:00"),
    ];
    // Invalid proposals never become runs.
    assert_eq!(
        tools
            .propose(propose("calendar.event.update", &ident))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument,
        "nothing to change"
    );
    let half = [
        ("summary", "x"),
        ("start", "2026-12-20T20:00:00+01:00"),
        ("new_start", "2026-12-21T20:00:00+01:00"),
    ];
    assert_eq!(
        tools
            .propose(propose("calendar.event.update", &half))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument,
        "a new start needs a new end"
    );
    let run = |tool: &'static str, v: Vec<(&'static str, &'static str)>| {
        let mut tools = tools.clone();
        async move {
            let p = tools.propose(propose(tool, &v)).await.unwrap().into_inner();
            assert!(p.requires_approval && p.risk == "high");
            let ap = tools
                .approve(ApproveRequest {
                    principal_id: "owner".into(),
                    run_id: p.run_id.clone(),
                })
                .await
                .unwrap()
                .into_inner();
            tools
                .execute(ExecuteRequest {
                    principal_id: "owner".into(),
                    run_id: p.run_id,
                    approval_id: ap.approval_id,
                    nonce: ap.nonce,
                })
                .await
                .unwrap()
                .into_inner()
        }
    };
    let one = r#"{"items":[{"id":"abc123","summary":"Cena con Anna","start":{"dateTime":"2026-12-20T20:00:00+01:00"}}]}"#;
    let two = r#"{"items":[{"id":"a1","summary":"Cena con Anna","start":{"dateTime":"2026-12-20T20:00:00+01:00"}},{"id":"a2","summary":"Cena con Anna","start":{"dateTime":"2026-12-20T19:00:00Z"}}]}"#;

    // Two events match: nothing is changed.
    let before = fake.seen.lock().unwrap().len();
    fake.queue(200, two);
    let r = run("calendar.event.delete", ident.to_vec()).await;
    assert_eq!(
        (r.state.as_str(), r.detail.as_str()),
        ("FAILED", "event_ambiguous"),
        "{r:?}"
    );
    assert_eq!(
        fake.seen.lock().unwrap().len(),
        before + 1,
        "only the lookup was sent"
    );

    // One event: it is deleted by its id.
    fake.queue(200, one);
    fake.queue(204, "");
    let r = run("calendar.event.delete", ident.to_vec()).await;
    assert_eq!(r.state, "SUCCEEDED", "{r:?}");
    {
        let seen = fake.seen.lock().unwrap();
        assert_eq!(
            seen[seen.len() - 1].0,
            "/calendar/v3/calendars/primary/events/abc123"
        );
    }

    // One event: it is patched with exactly the approved fields.
    fake.queue(200, one);
    fake.queue(200, "{}");
    let upd = vec![
        ("summary", "Cena con Anna"),
        ("start", "2026-12-20T20:00:00+01:00"),
        ("new_summary", "Cena da Anna"),
        ("new_start", "2026-12-21T20:00:00+01:00"),
        ("new_end", "2026-12-21T22:00:00+01:00"),
    ];
    let r = run("calendar.event.update", upd).await;
    assert_eq!(r.state, "SUCCEEDED", "{r:?}");
    {
        let seen = fake.seen.lock().unwrap();
        let (path, body) = &seen[seen.len() - 1];
        assert_eq!(path, "/calendar/v3/calendars/primary/events/abc123");
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(v["summary"], "Cena da Anna");
        assert_eq!(v["end"]["dateTime"], "2026-12-21T22:00:00+01:00");
    }

    // No match: nothing is changed.
    fake.queue(200, r#"{"items":[]}"#);
    let r = run("calendar.event.delete", ident.to_vec()).await;
    assert_eq!(
        (r.state.as_str(), r.detail.as_str()),
        ("FAILED", "event_not_found"),
        "{r:?}"
    );
    let _ = core.kill();
    let _ = core.wait();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mail_reply_is_stored_in_the_thread_after_approval_and_is_never_sent() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    let log = cl.dir().join("core.log");
    std::fs::create_dir_all(&ws).unwrap();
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
    for a in [
        "connector.import",
        "connector.auth",
        "connector.read",
        "tool.gmail.draft.reply",
        "tool.approve",
    ] {
        store.add_rule("owner", a, Effect::Allow, t).await.unwrap();
    }
    let fake = Fake::default();
    let port = fake.start().await;
    let mut core = spawn_core_with(
        &cl,
        &sock,
        &keys,
        &ws,
        port,
        &log,
        &["--google-api-test-port", &port.to_string()],
    );
    let ch = connect(&sock).await;
    let mut c = ConnectorServiceClient::new(ch.clone());
    let tools = ToolServiceClient::new(ch);
    c.import_client(ImportClientRequest {
        principal_id: "owner".into(),
        provider: "google".into(),
        client_json: client_json(),
    })
    .await
    .unwrap();
    let a = c
        .begin_auth(BeginAuthRequest {
            principal_id: "owner".into(),
            provider: "google".into(),
            operations: vec![
                "calendar.events.list".into(),
                "calendar.events.insert".into(),
            ],
        })
        .await
        .unwrap()
        .into_inner();
    fake.token(true, &format!("openid {GMAIL} {GMAIL_COMPOSE}"));
    redirect(
        &a.authorization_url,
        &format!("code=C&state={}", param(&a.authorization_url, "state")),
    )
    .await
    .unwrap();
    wait_state(&mut c, "CONNECTED").await;
    let reply = |tool_args: Vec<ToolArg>| {
        let mut tools = tools.clone();
        async move {
            let p = tools
                .propose(ProposeRequest {
                    principal_id: "owner".into(),
                    tool: "gmail.draft.reply".into(),
                    args: tool_args,
                    device_id: String::new(),
                })
                .await
                .unwrap()
                .into_inner();
            assert!(
                p.requires_approval && p.diff.contains("non viene inviata"),
                "{}",
                p.diff
            );
            let ap = tools
                .approve(ApproveRequest {
                    principal_id: "owner".into(),
                    run_id: p.run_id.clone(),
                })
                .await
                .unwrap()
                .into_inner();
            tools
                .execute(ExecuteRequest {
                    principal_id: "owner".into(),
                    run_id: p.run_id,
                    approval_id: ap.approval_id,
                    nonce: ap.nonce,
                })
                .await
                .unwrap()
                .into_inner()
        }
    };
    let a = |v: &[(&str, &str)]| -> Vec<ToolArg> {
        v.iter()
            .map(|(n, x)| ToolArg {
                name: (*n).into(),
                value: (*x).into(),
            })
            .collect()
    };
    // A subject with a quote is refused before the owner is asked.
    let bad = tools
        .clone()
        .propose(ProposeRequest {
            principal_id: "owner".into(),
            tool: "gmail.draft.reply".into(),
            args: a(&[("subject", "a\"b"), ("body", "x")]),
            device_id: String::new(),
        })
        .await;
    assert_eq!(bad.unwrap_err().code(), Code::InvalidArgument);

    // No message with that subject: no draft is written.
    fake.queue(200, r#"{"messages":[{"id":"m0"}]}"#);
    fake.queue(200, r#"{"threadId":"t0","payload":{"headers":[{"name":"Subject","value":"Altro"},{"name":"From","value":"x@example.it"}]}}"#);
    let r = reply(a(&[("subject", "Cena di sabato"), ("body", "Ci sono.")])).await;
    assert_eq!(
        (r.state.as_str(), r.detail.as_str()),
        ("FAILED", "conversation_not_found"),
        "{r:?}"
    );

    // A matching conversation: the draft goes to the sender, in the same thread, with the threading headers.
    fake.queue(200, r#"{"messages":[{"id":"m1"}]}"#);
    fake.queue(
        200,
        r#"{"threadId":"t1","payload":{"headers":[{"name":"Subject","value":"Cena di sabato"},{"name":"From","value":"Anna Rossi <anna@example.it>"},{"name":"Message-ID","value":"<abc@mail.example>"}]}}"#,
    );
    fake.queue(200, r#"{"id":"d1"}"#);
    let r = reply(a(&[
        ("subject", "Cena di sabato"),
        ("body", "Ci sono, alle 20."),
    ]))
    .await;
    assert_eq!(r.state, "SUCCEEDED", "{r:?}");
    assert!(
        r.output.contains("anna@example.it") && r.output.contains("Non è stata inviata"),
        "{}",
        r.output
    );
    {
        let seen = fake.seen.lock().unwrap();
        let (path, body) = &seen[seen.len() - 1];
        assert_eq!(path, "/gmail/v1/users/me/drafts");
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(v["message"]["threadId"], "t1");
        let raw = v["message"]["raw"].as_str().unwrap();
        let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let bits: String = raw
            .chars()
            .map(|c| format!("{:06b}", alphabet.find(c).unwrap()))
            .collect();
        let bytes: Vec<u8> = bits
            .as_bytes()
            .chunks(8)
            .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 2).unwrap())
            .collect();
        let msg = String::from_utf8(bytes).unwrap();
        assert!(msg.contains("To: anna@example.it\r\n"), "{msg}");
        assert!(msg.contains("Subject: Re: Cena di sabato\r\n"), "{msg}");
        assert!(msg.contains("In-Reply-To: <abc@mail.example>\r\n"), "{msg}");
    }
    let _ = core.kill();
    let _ = core.wait();
}
