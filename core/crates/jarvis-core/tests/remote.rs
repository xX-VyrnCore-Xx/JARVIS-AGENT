//! Remote pairing over mutually authenticated TLS 1.3 (REQ-IAM-001, REQ-IAM-005, REQ-DEP-002,
//! REQ-CTX-002): real TCP + TLS, real PostgreSQL, real daemon, devices with their own certificates.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    CommandEnvelope, ControlAction, ControlRequest, ErrorClass, PairRequest, RevokeDeviceRequest,
    SubscribeRequest, command_result::Outcome, control_service_client::ControlServiceClient,
    core_service_client::CoreServiceClient, event_service_client::EventServiceClient,
    health_service_client::HealthServiceClient, pairing_service_client::PairingServiceClient,
};
use jarvis_core::Daemon;
use jarvis_core::tls::{Identity, client_config, server_config};
use jarvis_domain::{Clock, Effect};
use jarvis_store::Store;
use jarvis_testkit::Cluster;
use rustls::pki_types::ServerName;
use time::OffsetDateTime;
use tokio::net::{TcpStream, UnixStream};
use tokio_rustls::TlsConnector;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

const ACT: &str = "test.append";
const AGG: &str = "c1d2e3f4-0a1b-4c2d-8e3f-4a5b6c7d8e04";

struct Real;
impl Clock for Real {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

struct Env {
    cl: Cluster,
    store: Store,
    sock: PathBuf,
    addr: SocketAddr,
    server_fp: [u8; 32],
    daemon: Arc<Daemon>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

async fn boot() -> Env {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 8).unwrap();
    let daemon = Daemon::new(store.clone(), Arc::new(Real), None);
    daemon.start().await.unwrap();
    let sock = cl.dir().join("core.sock");
    let id = Identity::generate("jarvis-core").unwrap();
    let server_fp = id.fingerprint();
    let listener = jarvis_core::remote::bind("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let tls = server_config(&id).unwrap();
    let (d1, s1) = (daemon.clone(), sock.clone());
    let uds = tokio::spawn(async move {
        d1.serve(&s1, std::future::pending::<()>()).await.unwrap();
    });
    let d2 = daemon.clone();
    let rem = tokio::spawn(async move {
        d2.serve_remote(listener, tls, std::future::pending::<()>())
            .await
            .unwrap();
    });
    for _ in 0..100 {
        if UnixStream::connect(&sock).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Env {
        cl,
        store,
        sock,
        addr,
        server_fp,
        daemon,
        tasks: vec![uds, rem],
    }
}

async fn owner(sock: &std::path::Path) -> Channel {
    let p = sock.to_path_buf();
    Endpoint::try_from("http://[::]:50051")
        .unwrap()
        .connect_with_connector(service_fn(move |_| {
            let p = p.clone();
            async move { Ok::<_, std::io::Error>(TokioIo::new(UnixStream::connect(p).await?)) }
        }))
        .await
        .unwrap()
}

async fn remote(
    addr: SocketAddr,
    device: &Identity,
    pin: [u8; 32],
) -> Result<Channel, tonic::transport::Error> {
    let cfg = client_config(device, pin).unwrap();
    Endpoint::try_from("http://jarvis-core:50051")
        .unwrap()
        .connect_with_connector(service_fn(move |_| {
            let cfg = cfg.clone();
            async move {
                let tcp = TcpStream::connect(addr).await?;
                let name = ServerName::try_from("jarvis-core").map_err(std::io::Error::other)?;
                let tls = TlsConnector::from(cfg).connect(name, tcp).await?;
                Ok::<_, std::io::Error>(TokioIo::new(tls))
            }
        }))
        .await
}

fn cmd(id: &str, principal: &str) -> CommandEnvelope {
    CommandEnvelope {
        command_id: id.into(),
        principal_id: principal.into(),
        correlation_id: "5d1c6a8e-9a53-4f56-8f0f-1e8a9a3f2b02".into(),
        schema_version: 1,
        expected_revision: 0,
        deadline: Some(prost_types::Timestamp {
            seconds: OffsetDateTime::now_utc().unix_timestamp() + 60,
            nanos: 0,
        }),
        command_type: ACT.into(),
        payload: b"x".to_vec(),
        aggregate_id: AGG.into(),
    }
}

fn id(n: u32) -> String {
    format!("0b6f7e0e-2f55-4c40-9d1f-6f1f3a1f{n:04x}")
}

async fn pairing_code(e: &Env, principal: &str) -> String {
    let mut k = ControlServiceClient::new(owner(&e.sock).await);
    k.apply(ControlRequest {
        action: ControlAction::CreatePairing as i32,
        principal_id: principal.into(),
        reason: String::new(),
    })
    .await
    .unwrap()
    .into_inner()
    .pairing_code
}

async fn pair(e: &Env, device: &Identity, code: &str) -> Result<String, tonic::Status> {
    let ch = remote(e.addr, device, e.server_fp).await.unwrap();
    PairingServiceClient::new(ch)
        .pair(PairRequest {
            pairing_code: code.into(),
        })
        .await
        .map(|r| r.into_inner().principal_id)
}

fn err_code(r: &jarvis_contracts::v1::CommandResult) -> (ErrorClass, String) {
    match r.outcome.as_ref().unwrap() {
        Outcome::Error(e) => (ErrorClass::try_from(e.error_class).unwrap(), e.code.clone()),
        Outcome::Payload(_) => panic!("expected error"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn unpaired_device_can_do_nothing_and_a_wrong_pin_cannot_even_connect() {
    let e = boot().await;
    let stranger = Identity::generate("device").unwrap();
    let ch = remote(e.addr, &stranger, e.server_fp).await.unwrap();
    // Authenticated at the TLS layer, but not paired: every real service refuses it.
    let mut c = CoreServiceClient::new(ch.clone());
    assert_eq!(
        c.execute(cmd(&id(1), "dev1")).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    let mut ev = EventServiceClient::new(ch.clone());
    let req = SubscribeRequest {
        principal_id: "dev1".into(),
        after_cursor: 0,
    };
    assert_eq!(
        ev.subscribe(req).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    let mut p = PairingServiceClient::new(ch.clone());
    assert_eq!(
        p.revoke(RevokeDeviceRequest {}).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );
    // Control and Health are not mounted on the remote listener at all.
    let mut k = ControlServiceClient::new(ch.clone());
    let r = ControlRequest {
        action: ControlAction::EmergencyStop as i32,
        ..Default::default()
    };
    assert_eq!(
        k.apply(r).await.unwrap_err().code(),
        tonic::Code::Unimplemented
    );
    let mut h = HealthServiceClient::new(ch);
    assert_eq!(
        h.live(jarvis_contracts::v1::LiveRequest {})
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unimplemented
    );
    assert_eq!(
        e.daemon.status().phase,
        jarvis_contracts::v1::RuntimePhase::Ready
    );
    // A device that pins the wrong server fingerprint refuses to talk (mutual identity check).
    assert!(remote(e.addr, &stranger, [7u8; 32]).await.is_err());
    // A wrong or empty code pairs nothing.
    assert_eq!(
        pair(&e, &stranger, "not-a-code").await.unwrap_err().code(),
        tonic::Code::PermissionDenied
    );
    assert_eq!(
        pair(&e, &stranger, "").await.unwrap_err().code(),
        tonic::Code::InvalidArgument
    );
    let (db, conn) = e.cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let n: i64 = db
        .query_one("select count(*) from security.device", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(n, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_binds_the_certificate_to_a_principal_that_stays_default_deny_until_granted() {
    let e = boot().await;
    let phone = Identity::generate("phone").unwrap();
    let code = pairing_code(&e, "phone").await;
    assert_eq!(pair(&e, &phone, &code).await.unwrap(), "phone");

    let ch = remote(e.addr, &phone, e.server_fp).await.unwrap();
    let mut c = CoreServiceClient::new(ch.clone());
    // Paired but nothing granted yet: default deny.
    let r = c.execute(cmd(&id(1), "phone")).await.unwrap().into_inner();
    assert_eq!(
        err_code(&r),
        (ErrorClass::PermissionDenied, "policy.denied".into())
    );
    e.store
        .add_rule("phone", ACT, Effect::Allow, OffsetDateTime::now_utc())
        .await
        .unwrap();
    assert_eq!(
        c.execute(cmd(&id(2), "phone"))
            .await
            .unwrap()
            .into_inner()
            .new_revision,
        1
    );
    // The principal is taken from the certificate: claiming another principal is refused outright.
    e.store
        .register_principal(
            "admin",
            jarvis_store::PrincipalKind::OwnerDevice,
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    e.store
        .add_rule("admin", ACT, Effect::Allow, OffsetDateTime::now_utc())
        .await
        .unwrap();
    let r = c.execute(cmd(&id(3), "admin")).await.unwrap().into_inner();
    assert_eq!(
        err_code(&r),
        (ErrorClass::PermissionDenied, "principal.mismatch".into())
    );
    let mut ev = EventServiceClient::new(ch);
    let forged = SubscribeRequest {
        principal_id: "admin".into(),
        after_cursor: 0,
    };
    assert_eq!(
        ev.subscribe(forged).await.unwrap_err().code(),
        tonic::Code::PermissionDenied
    );
    assert!(e.store.verify_audit(None).await.unwrap().records > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pairing_code_cannot_be_replayed_by_another_device_or_reused() {
    let e = boot().await;
    let (a, b) = (
        Identity::generate("a").unwrap(),
        Identity::generate("b").unwrap(),
    );
    let code = pairing_code(&e, "phone").await;
    assert_eq!(pair(&e, &a, &code).await.unwrap(), "phone");
    // Captured code replayed from another device, and again from the same one.
    assert_eq!(
        pair(&e, &b, &code).await.unwrap_err().code(),
        tonic::Code::PermissionDenied
    );
    assert_eq!(
        pair(&e, &a, &code).await.unwrap_err().code(),
        tonic::Code::PermissionDenied
    );
    // An already-paired certificate cannot be bound to a second principal with a fresh code.
    let other = pairing_code(&e, "tablet").await;
    assert_eq!(
        pair(&e, &a, &other).await.unwrap_err().code(),
        tonic::Code::PermissionDenied
    );
    // ... and that rejected attempt did not burn the code for a legitimate device.
    assert_eq!(pair(&e, &b, &other).await.unwrap(), "tablet");
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_attempts_are_throttled_per_certificate() {
    let e = boot().await;
    let d = Identity::generate("guesser").unwrap();
    let mut last = tonic::Code::Ok;
    for _ in 0..7 {
        last = pair(&e, &d, "guess").await.unwrap_err().code();
    }
    assert_eq!(last, tonic::Code::ResourceExhausted);
    // A different certificate is unaffected.
    let other = Identity::generate("other").unwrap();
    assert_eq!(
        pair(&e, &other, "guess").await.unwrap_err().code(),
        tonic::Code::PermissionDenied
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn revocation_closes_a_remote_stream_within_the_enforcement_interval() {
    let e = boot().await;
    e.daemon
        .set_enforcement_interval(Duration::from_millis(200));
    let phone = Identity::generate("phone").unwrap();
    let code = pairing_code(&e, "phone").await;
    pair(&e, &phone, &code).await.unwrap();
    let now = OffsetDateTime::now_utc();
    e.store
        .add_rule("phone", "events.subscribe", Effect::Allow, now)
        .await
        .unwrap();
    e.store
        .add_rule("phone", ACT, Effect::Allow, now)
        .await
        .unwrap();

    let ch = remote(e.addr, &phone, e.server_fp).await.unwrap();
    CoreServiceClient::new(ch.clone())
        .execute(cmd(&id(1), "phone"))
        .await
        .unwrap();
    let mut s = EventServiceClient::new(ch.clone())
        .subscribe(SubscribeRequest {
            principal_id: "phone".into(),
            after_cursor: 0,
        })
        .await
        .unwrap()
        .into_inner();
    assert!(
        s.message().await.unwrap().is_some(),
        "first event is delivered"
    );

    // The owner revokes the principal locally; the open remote stream must end.
    let mut k = ControlServiceClient::new(owner(&e.sock).await);
    k.apply(ControlRequest {
        action: ControlAction::RevokePrincipal as i32,
        principal_id: "phone".into(),
        reason: String::new(),
    })
    .await
    .unwrap();
    let ended = tokio::time::timeout(Duration::from_millis(1500), s.message())
        .await
        .expect("revoked device kept its stream open");
    assert_eq!(ended.unwrap_err().code(), tonic::Code::Unauthenticated);
    // New requests from the same certificate fail too.
    let r = CoreServiceClient::new(ch)
        .execute(cmd(&id(2), "phone"))
        .await
        .unwrap_err();
    assert_eq!(r.code(), tonic::Code::Unauthenticated);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paired_device_can_revoke_itself() {
    let e = boot().await;
    let phone = Identity::generate("phone").unwrap();
    let code = pairing_code(&e, "phone").await;
    pair(&e, &phone, &code).await.unwrap();
    e.store
        .add_rule("phone", ACT, Effect::Allow, OffsetDateTime::now_utc())
        .await
        .unwrap();
    let ch = remote(e.addr, &phone, e.server_fp).await.unwrap();
    assert_eq!(
        CoreServiceClient::new(ch.clone())
            .execute(cmd(&id(1), "phone"))
            .await
            .unwrap()
            .into_inner()
            .new_revision,
        1
    );
    PairingServiceClient::new(ch.clone())
        .revoke(RevokeDeviceRequest {})
        .await
        .unwrap();
    assert_eq!(
        CoreServiceClient::new(ch)
            .execute(cmd(&id(2), "phone"))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Unauthenticated
    );
    // The principal itself is not revoked; only this certificate lost its binding.
    assert_eq!(
        e.store.authorize("phone", ACT).await.unwrap(),
        jarvis_domain::Decision::Allow
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_remote_listener_refuses_wildcards_and_survives_garbage() {
    assert!(
        jarvis_core::remote::bind("0.0.0.0:0".parse().unwrap())
            .await
            .is_err()
    );
    assert!(
        jarvis_core::remote::bind("[::]:0".parse().unwrap())
            .await
            .is_err()
    );
    // A publicly routable address is refused before any socket is opened.
    for public in ["8.8.8.8:0", "[2001:4860:4860::8888]:0"] {
        let err = jarvis_core::remote::bind(public.parse().unwrap())
            .await
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput, "{public}");
    }
    let e = boot().await;
    use tokio::io::AsyncWriteExt;
    let mut raw = TcpStream::connect(e.addr).await.unwrap();
    raw.write_all(b"GET / HTTP/1.1\r\n\r\nnot tls at all")
        .await
        .unwrap();
    drop(raw);
    // Plain TCP without TLS never reaches the services; a valid device still works afterwards.
    let d = Identity::generate("d").unwrap();
    assert_eq!(
        pair(&e, &d, "x").await.unwrap_err().code(),
        tonic::Code::PermissionDenied
    );
    for t in &e.tasks {
        assert!(!t.is_finished());
    }
}

#[test]
fn the_app_creates_the_core_identity_once_and_never_replaces_it() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("jarvis-ident-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let run = || {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
            .args(["ensure-identity", dir.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let first = run();
    assert_eq!(first.len(), 64, "a SHA-256 fingerprint in hex");
    assert_eq!(
        run(),
        first,
        "a second call keeps the identity paired devices already pin"
    );
    let mode = |p: &str| std::fs::metadata(dir.join(p)).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode("core.key.der"), 0o600, "the private key is owner-only");
    assert_eq!(
        std::fs::metadata(&dir).unwrap().permissions().mode() & 0o077,
        0,
        "the directory is private"
    );
    // The identity it wrote is the one the listener loads.
    let loaded = Identity::load(&dir, "core").unwrap();
    assert_eq!(
        jarvis_core::tls::fingerprint_hex(&loaded.fingerprint()),
        first
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn dotnet_device(args: &[&str]) -> Option<std::process::Output> {
    let proj = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../apps/windows/src/Jarvis.Cli");
    std::process::Command::new("dotnet")
        .args(["run", "--project"])
        .arg(proj)
        .arg("--")
        .args(args)
        .env("DOTNET_NOLOGO", "1")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .output()
        .ok()
}

/// The Windows client's transport (C#, `apps/windows/src/Jarvis.Transport`) against the real Core listener: it must pin the
/// Core, present its own certificate and redeem a pairing code exactly once. This proves the .NET transport on whatever host
/// runs the test; it does not prove WinUI or Windows (SChannel/DPAPI).
#[tokio::test(flavor = "multi_thread")]
async fn the_dotnet_device_transport_pairs_with_the_real_core_and_is_pinned() {
    if std::process::Command::new("dotnet")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("SKIPPED: dotnet is not installed on this host");
        return;
    }
    let e = boot().await;
    let dir = std::env::temp_dir().join(format!("jarvis-dev-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let port = e.addr.port().to_string();
    let fp = jarvis_core::tls::fingerprint_hex(&e.server_fp);
    let base = |extra: &[&str], fp: &str| -> Vec<String> {
        let mut v: Vec<String> = [
            "--host",
            "127.0.0.1",
            "--port",
            &port,
            "--fingerprint",
            fp,
            "--identity-dir",
            dir.to_str().unwrap(),
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        v.extend(extra.iter().map(|s| (*s).to_owned()));
        v
    };
    let run = |cmd: &str, extra: &[&str], fp: &str| {
        let mut a = vec![cmd.to_owned()];
        a.extend(base(extra, fp));
        let refs: Vec<&str> = a.iter().map(String::as_str).collect();
        dotnet_device(&refs).expect("dotnet ran")
    };
    // A wrong pin is refused before anything is sent.
    let wrong = "00".repeat(32);
    let code = pairing_code(&e, "win-dev1").await;
    let bad = run("pair", &["--code", &code], &wrong);
    if bad.status.code() == Some(3) {
        eprintln!(
            "SKIPPED: this host's .NET cannot do TLS 1.3 (the Core requires it): {}",
            String::from_utf8_lossy(&bad.stderr).trim()
        );
        return;
    }
    assert!(
        !bad.status.success(),
        "a device with the wrong pin must not connect: {}",
        String::from_utf8_lossy(&bad.stdout)
    );
    // The right pin pairs, once.
    let ok = run("pair", &["--code", &code], &fp);
    let out = String::from_utf8_lossy(&ok.stdout).to_string();
    assert!(
        ok.status.success(),
        "pairing failed: {out} {}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert!(out.contains("paired as win-dev1"), "{out}");
    // History from the .NET device: list, rename, read back.
    {
        use jarvis_contracts::v1::{
            CreateConversationRequest, conversation_service_client::ConversationServiceClient,
        };
        let now = OffsetDateTime::now_utc();
        for a in [
            "conversation.create",
            "conversation.read",
            "conversation.rename",
        ] {
            e.store
                .add_rule("win-dev1", a, Effect::Allow, now)
                .await
                .unwrap();
        }
        let id = ConversationServiceClient::new(owner(&e.sock).await)
            .create(CreateConversationRequest {
                principal_id: "win-dev1".into(),
                title: "da Mac".into(),
                classification: "internal".into(),
            })
            .await
            .unwrap()
            .into_inner()
            .conversation_id;
        let listed = run("conversations", &["--principal", "win-dev1"], &fp);
        let text = String::from_utf8_lossy(&listed.stdout).to_string();
        assert!(
            listed.status.success() && text.contains(&id) && text.contains("da Mac"),
            "{text}"
        );
        let renamed = run(
            "rename",
            &[
                "--principal",
                "win-dev1",
                "--conversation",
                &id,
                "--title",
                "da Windows",
            ],
            &fp,
        );
        assert!(
            renamed.status.success(),
            "{}",
            String::from_utf8_lossy(&renamed.stderr)
        );
        let after = run("conversations", &["--principal", "win-dev1"], &fp);
        assert!(String::from_utf8_lossy(&after.stdout).contains("da Windows"));
    }
    let again = run("pair", &["--code", &code], &fp);
    assert!(!again.status.success(), "a pairing code works once");
    // The device ends its own binding.
    let rev = run("revoke", &[], &fp);
    assert!(
        rev.status.success(),
        "{}",
        String::from_utf8_lossy(&rev.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
    for t in e.tasks {
        t.abort();
    }
}

/// A second device paired as the owner sees the owner's conversations (history sync), newest first and paged; a device
/// paired as someone else sees none of them and cannot name the owner as itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_paired_as_the_owner_lists_the_same_conversations_and_a_stranger_sees_none() {
    use jarvis_contracts::v1::{
        CreateConversationRequest, ListConversationsRequest,
        conversation_service_client::ConversationServiceClient,
    };
    let e = boot().await;
    let now = OffsetDateTime::now_utc();
    let code = pairing_code(&e, "sync-owner").await;
    let win = Identity::generate("windows").unwrap();
    assert_eq!(pair(&e, &win, &code).await.unwrap(), "sync-owner");
    let code2 = pairing_code(&e, "sync-other").await;
    let stranger = Identity::generate("stranger").unwrap();
    pair(&e, &stranger, &code2).await.unwrap();
    for (p, a) in [
        ("sync-owner", "conversation.create"),
        ("sync-owner", "conversation.read"),
        ("sync-owner", "conversation.rename"),
        ("sync-owner", "conversation.archive"),
        ("sync-other", "conversation.read"),
    ] {
        e.store.add_rule(p, a, Effect::Allow, now).await.unwrap();
    }
    let mut local = ConversationServiceClient::new(owner(&e.sock).await);
    for t in ["uno", "due", "tre"] {
        local
            .create(CreateConversationRequest {
                principal_id: "sync-owner".into(),
                title: t.into(),
                classification: "internal".into(),
            })
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let mut remote_c =
        ConversationServiceClient::new(remote(e.addr, &win, e.server_fp).await.unwrap());
    let req = |limit, before: &str| ListConversationsRequest {
        principal_id: "sync-owner".into(),
        limit,
        before: before.into(),
        include_archived: false,
    };
    let all = remote_c
        .list_conversations(req(0, ""))
        .await
        .unwrap()
        .into_inner()
        .conversations;
    assert_eq!(
        all.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(),
        ["tre", "due", "uno"],
        "newest first"
    );
    let first = remote_c
        .list_conversations(req(2, ""))
        .await
        .unwrap()
        .into_inner()
        .conversations;
    assert_eq!(first.len(), 2);
    let next = remote_c
        .list_conversations(req(2, &first[1].last_activity))
        .await
        .unwrap()
        .into_inner()
        .conversations;
    assert_eq!(
        next.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(),
        ["uno"]
    );
    // Rename from the second device shows up in the list; a blank title is refused; a stranger cannot rename it.
    let target = all[2].conversation_id.clone();
    let rn = |p: &str, t: &str| jarvis_contracts::v1::RenameConversationRequest {
        principal_id: p.into(),
        conversation_id: target.clone(),
        title: t.into(),
    };
    remote_c
        .rename_conversation(rn("sync-owner", "  Progetto Alfa "))
        .await
        .unwrap();
    assert_eq!(
        remote_c
            .rename_conversation(rn("sync-owner", "   "))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::InvalidArgument
    );
    let again = remote_c
        .list_conversations(req(0, ""))
        .await
        .unwrap()
        .into_inner()
        .conversations;
    assert!(again.iter().any(|c| c.title == "Progetto Alfa"));
    // Archive from the device hides it from the default list, keeps it with include_archived, and restoring brings it back.
    let arch = |a: bool| jarvis_contracts::v1::ArchiveConversationRequest {
        principal_id: "sync-owner".into(),
        conversation_id: target.clone(),
        archived: a,
    };
    remote_c.archive_conversation(arch(true)).await.unwrap();
    let hidden = remote_c
        .list_conversations(req(0, ""))
        .await
        .unwrap()
        .into_inner()
        .conversations;
    assert_eq!(hidden.len(), 2);
    let mut with = req(0, "");
    with.include_archived = true;
    let everything = remote_c
        .list_conversations(with)
        .await
        .unwrap()
        .into_inner()
        .conversations;
    assert_eq!(everything.len(), 3);
    assert!(everything.iter().any(|c| c.archived));
    remote_c.archive_conversation(arch(false)).await.unwrap();
    assert_eq!(
        remote_c
            .list_conversations(req(0, ""))
            .await
            .unwrap()
            .into_inner()
            .conversations
            .len(),
        3
    );
    // The same device cannot claim to be somebody else.
    let spoof = remote_c
        .list_conversations(ListConversationsRequest {
            principal_id: "sync-other".into(),
            limit: 0,
            before: String::new(),
            include_archived: false,
        })
        .await
        .unwrap_err();
    assert_eq!(spoof.code(), tonic::Code::PermissionDenied);
    // A device paired as another principal sees an empty list, not the owner's.
    let mut sc =
        ConversationServiceClient::new(remote(e.addr, &stranger, e.server_fp).await.unwrap());
    let none = sc
        .list_conversations(ListConversationsRequest {
            principal_id: "sync-other".into(),
            limit: 0,
            before: String::new(),
            include_archived: false,
        })
        .await
        .unwrap()
        .into_inner()
        .conversations;
    assert!(none.is_empty());
    for t in e.tasks {
        t.abort();
    }
}

/// A paired device sees goals and the autonomy state but cannot change anything, even with allow rules for the writes.
#[tokio::test(flavor = "multi_thread")]
async fn a_paired_device_can_read_goals_and_autonomy_but_never_change_them() {
    use jarvis_contracts::v1::{
        AutonomyRequest, AutonomySwitchRequest, ListGoalsRequest, ListTriggersRequest,
        automation_service_client::AutomationServiceClient,
    };
    let e = boot().await;
    let code = pairing_code(&e, "goal-viewer").await;
    let dev = Identity::generate("viewer").unwrap();
    pair(&e, &dev, &code).await.unwrap();
    let now = OffsetDateTime::now_utc();
    for a in [
        "goal.read",
        "autonomy.read",
        "autonomy.control",
        "goal.write",
    ] {
        e.store
            .add_rule("goal-viewer", a, Effect::Allow, now)
            .await
            .unwrap();
    }
    let mut c = AutomationServiceClient::new(remote(e.addr, &dev, e.server_fp).await.unwrap());
    c.list_goals(ListGoalsRequest {
        principal_id: "goal-viewer".into(),
    })
    .await
    .unwrap();
    c.list_triggers(ListTriggersRequest {
        principal_id: "goal-viewer".into(),
    })
    .await
    .unwrap();
    c.autonomy(AutonomyRequest {
        principal_id: "goal-viewer".into(),
    })
    .await
    .unwrap();
    let off = c
        .set_autonomy(AutonomySwitchRequest {
            principal_id: "goal-viewer".into(),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(off.code(), tonic::Code::PermissionDenied);
    // Without the read rule the device sees nothing either.
    let code2 = pairing_code(&e, "no-rules").await;
    let dev2 = Identity::generate("norules").unwrap();
    pair(&e, &dev2, &code2).await.unwrap();
    let mut c2 = AutomationServiceClient::new(remote(e.addr, &dev2, e.server_fp).await.unwrap());
    let denied = c2
        .list_goals(ListGoalsRequest {
            principal_id: "no-rules".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(denied.code(), tonic::Code::PermissionDenied);
    for t in e.tasks {
        t.abort();
    }
}

/// A paired device can search and list memories that are not sensitive; sensitive ones never reach it even when its policy
/// allows them, and it cannot write, correct, forget or export.
#[tokio::test(flavor = "multi_thread")]
async fn a_paired_device_reads_non_sensitive_memories_and_never_writes_or_sees_sensitive_ones() {
    use jarvis_contracts::v1::{
        MemoryExportRequest, MemoryForgetRequest, MemoryListRequest, MemorySearchRequest,
        RememberRequest, memory_service_client::MemoryServiceClient,
    };
    let e = boot().await;
    let code = pairing_code(&e, "mem-owner").await;
    let dev = Identity::generate("memdev").unwrap();
    pair(&e, &dev, &code).await.unwrap();
    let now = OffsetDateTime::now_utc();
    for a in [
        "memory.write",
        "memory.read",
        "memory.sensitive",
        "memory.delete",
        "memory.export",
    ] {
        e.store
            .add_rule("mem-owner", a, Effect::Allow, now)
            .await
            .unwrap();
    }
    let rem = |class: &str, text: &str| RememberRequest {
        principal_id: "mem-owner".into(),
        memory_type: "semantic".into(),
        scope: "global".into(),
        classification: class.into(),
        content: text.into(),
        source_kind: "owner_stated".into(),
        source_ref: "owner".into(),
        ..Default::default()
    };
    let mut local = MemoryServiceClient::new(owner(&e.sock).await);
    let open = local
        .remember(rem("internal", "il gatto Pixel dorme sul divano"))
        .await
        .unwrap()
        .into_inner()
        .memory_id;
    local
        .remember(rem("sensitive", "il codice segreto del gatto Pixel"))
        .await
        .unwrap();
    let mut d = MemoryServiceClient::new(remote(e.addr, &dev, e.server_fp).await.unwrap());
    let list = d
        .list(MemoryListRequest {
            principal_id: "mem-owner".into(),
            scope: String::new(),
            limit: 50,
        })
        .await
        .unwrap()
        .into_inner()
        .records;
    assert!(list.iter().any(|m| m.content.contains("divano")));
    assert!(
        list.iter().all(|m| m.classification != "sensitive"),
        "sensitive memory leaked to a device"
    );
    let hits = d
        .search(MemorySearchRequest {
            principal_id: "mem-owner".into(),
            query: "gatto Pixel".into(),
            purpose: "owner_view".into(),
            max_classification: "internal".into(),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .hits;
    assert!(!hits.is_empty() && hits.iter().all(|h| h.classification != "sensitive"));
    let asked = d
        .search(MemorySearchRequest {
            principal_id: "mem-owner".into(),
            query: "gatto Pixel".into(),
            purpose: "owner_view".into(),
            max_classification: "sensitive".into(),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(asked.code(), tonic::Code::PermissionDenied);
    assert_eq!(
        d.remember(rem("internal", "x")).await.unwrap_err().code(),
        tonic::Code::PermissionDenied
    );
    assert_eq!(
        d.forget(MemoryForgetRequest {
            principal_id: "mem-owner".into(),
            memory_id: open
        })
        .await
        .unwrap_err()
        .code(),
        tonic::Code::PermissionDenied
    );
    assert_eq!(
        d.export(MemoryExportRequest {
            principal_id: "mem-owner".into(),
        })
        .await
        .unwrap_err()
        .code(),
        tonic::Code::PermissionDenied
    );
    for t in e.tasks {
        t.abort();
    }
}

/// Read-only views for a paired device: reads work when its policy allows them; every change (connectors, tools, agents,
/// device revocation, mailbox reads) is refused even with allow rules; the dashboard facts need `system.read`.
#[tokio::test(flavor = "multi_thread")]
async fn a_paired_device_gets_read_only_views_of_the_other_services() {
    use jarvis_contracts::v1::{
        AuditRequest, ConnectorStatusRequest, DevicesRequest, DisconnectRequest, ExecuteRequest,
        IncidentsRequest, ListAgentsRequest, ListRunsRequest, OverviewRequest, ReadRequest,
        RevokeDeviceByPrintRequest, agent_service_client::AgentServiceClient,
        connector_service_client::ConnectorServiceClient,
        security_service_client::SecurityServiceClient, system_service_client::SystemServiceClient,
        tool_service_client::ToolServiceClient,
    };
    let e = boot().await;
    let code = pairing_code(&e, "viewer2").await;
    let dev = Identity::generate("viewer2").unwrap();
    pair(&e, &dev, &code).await.unwrap();
    let now = OffsetDateTime::now_utc();
    for a in [
        "connector.read",
        "tool.runs.read",
        "agent.read",
        "security.read",
        "connector.write",
        "tool.execute",
        "agent.decide",
        "security.revoke",
    ] {
        e.store
            .add_rule("viewer2", a, Effect::Allow, now)
            .await
            .unwrap();
    }
    let ch = remote(e.addr, &dev, e.server_fp).await.unwrap();
    let p = || "viewer2".to_string();
    let denied = |c: tonic::Code| assert_eq!(c, tonic::Code::PermissionDenied);
    // Reads pass.
    let mut conn = ConnectorServiceClient::new(ch.clone());
    conn.status(ConnectorStatusRequest { principal_id: p() })
        .await
        .unwrap();
    ToolServiceClient::new(ch.clone())
        .list_runs(ListRunsRequest {
            principal_id: p(),
            ..Default::default()
        })
        .await
        .unwrap();
    AgentServiceClient::new(ch.clone())
        .list(ListAgentsRequest { principal_id: p() })
        .await
        .unwrap();
    let mut sec = SecurityServiceClient::new(ch.clone());
    sec.audit(AuditRequest {
        principal_id: p(),
        ..Default::default()
    })
    .await
    .unwrap();
    sec.incidents(IncidentsRequest { principal_id: p() })
        .await
        .unwrap();
    sec.devices(DevicesRequest { principal_id: p() })
        .await
        .unwrap();
    // Changes and mailbox reads are refused on the listener, allow rules or not.
    denied(
        conn.disconnect(DisconnectRequest {
            principal_id: p(),
            ..Default::default()
        })
        .await
        .unwrap_err()
        .code(),
    );
    denied(
        conn.read(ReadRequest {
            principal_id: p(),
            ..Default::default()
        })
        .await
        .unwrap_err()
        .code(),
    );
    denied(
        ToolServiceClient::new(ch.clone())
            .execute(ExecuteRequest {
                principal_id: p(),
                ..Default::default()
            })
            .await
            .unwrap_err()
            .code(),
    );
    denied(
        sec.revoke_device(RevokeDeviceByPrintRequest {
            principal_id: p(),
            ..Default::default()
        })
        .await
        .unwrap_err()
        .code(),
    );
    // The dashboard facts need their own rule.
    let mut sys = SystemServiceClient::new(ch);
    denied(sys.overview(OverviewRequest {}).await.unwrap_err().code());
    e.store
        .add_rule("viewer2", "system.read", Effect::Allow, now)
        .await
        .unwrap();
    sys.overview(OverviewRequest {}).await.unwrap();
    for t in e.tasks {
        t.abort();
    }
}
