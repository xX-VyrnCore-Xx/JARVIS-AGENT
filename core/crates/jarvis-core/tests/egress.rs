//! Egress gateway against a REAL loopback network capture server (REQ-PRV-003, CTX-003, PRV-005).
//! The capture server is a real TCP listener that records every byte the gateway sends.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};

use jarvis_contracts::v1::Connectivity;
use jarvis_core::Daemon;
use jarvis_core::egress::{EgressError, Gateway, LoopbackTcp};
use jarvis_domain::{Clock, DataClass, DenyReason};
use jarvis_store::{PrincipalKind, Store, notice_digest};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct Real;
impl Clock for Real {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

const NOTICE: &str =
    "The provider may retain prompts for up to 30 days; copies already sent cannot be recalled.";
const SECRET: &str = "nvapi-AbCdEfGhIjKlMnOpQrStUvWx";

/// Records every connection's bytes; answers with `reply`.
struct Capture {
    port: u16,
    seen: Arc<Mutex<Vec<Vec<u8>>>>,
}

async fn capture(reply: &'static str) -> Capture {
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
                let _ = c.read_to_end(&mut buf).await;
                s3.lock().unwrap().push(buf);
                let _ = c.write_all(reply.as_bytes()).await;
            });
        }
    });
    Capture { port, seen }
}

impl Capture {
    fn all(&self) -> Vec<u8> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .flatten()
            .copied()
            .collect()
    }

    fn connections(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

async fn boot() -> (Cluster, Store, Arc<Daemon>, Gateway) {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 8).unwrap();
    let daemon = Daemon::new(store.clone(), Arc::new(Real), None);
    daemon.start().await.unwrap();
    store
        .register_principal(
            "owner",
            PrincipalKind::OwnerDevice,
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    let gw = Gateway::new(daemon.clone(), Arc::new(LoopbackTcp));
    (cl, store, daemon, gw)
}

async fn enabled_connector(store: &Store, port: u16) -> uuid::Uuid {
    let now = OffsetDateTime::now_utc();
    let id = store
        .register_connector(
            "127.0.0.1",
            port,
            &["inference"],
            DataClass::Internal,
            NOTICE,
            now,
        )
        .await
        .unwrap();
    let (shown, digest) = store.connector_notice(id).await.unwrap().unwrap();
    assert_eq!(shown, NOTICE);
    store
        .enable_connector(id, digest, "owner", now)
        .await
        .unwrap();
    id
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_disabled_and_unacknowledged_destinations_never_see_a_byte() {
    let (_cl, store, _d, gw) = boot().await;
    let cap = capture("HTTP/1.1 200 OK\r\n\r\nok").await;
    let now = OffsetDateTime::now_utc();
    // Not registered at all.
    let r = gw
        .dispatch(
            "127.0.0.1",
            cap.port,
            "inference",
            Some(DataClass::Public),
            "hi",
        )
        .await;
    assert_eq!(r, Err(EgressError::Denied(DenyReason::UnknownDestination)));
    // Registered but disabled.
    let id = store
        .register_connector(
            "127.0.0.1",
            cap.port,
            &["inference"],
            DataClass::Internal,
            NOTICE,
            now,
        )
        .await
        .unwrap();
    let r = gw
        .dispatch(
            "127.0.0.1",
            cap.port,
            "inference",
            Some(DataClass::Public),
            "hi",
        )
        .await;
    assert_eq!(r, Err(EgressError::Denied(DenyReason::ConnectorDisabled)));
    // Enabling needs the digest of the notice the owner was shown, and the owner.
    let e = store
        .enable_connector(id, notice_digest("some other text"), "owner", now)
        .await
        .unwrap_err();
    assert!(
        matches!(e, jarvis_store::StoreError::Rejected(d) if d.code == "connector.notice_not_acknowledged")
    );
    store
        .register_principal("svc", PrincipalKind::Service, now)
        .await
        .unwrap();
    let e = store
        .enable_connector(id, notice_digest(NOTICE), "svc", now)
        .await
        .unwrap_err();
    assert!(matches!(e, jarvis_store::StoreError::Rejected(d) if d.code == "connector.not_owner"));
    assert_eq!(cap.connections(), 0, "nothing was dispatched");
    // Once acknowledged it works, and disabling stops it again.
    store
        .enable_connector(id, notice_digest(NOTICE), "owner", now)
        .await
        .unwrap();
    let ok = gw
        .dispatch(
            "127.0.0.1",
            cap.port,
            "inference",
            Some(DataClass::Public),
            "hi",
        )
        .await
        .unwrap();
    assert_eq!((ok.status, cap.connections()), (200, 1));
    store.disable_connector(id, now).await.unwrap();
    let r = gw
        .dispatch(
            "127.0.0.1",
            cap.port,
            "inference",
            Some(DataClass::Public),
            "hi",
        )
        .await;
    assert_eq!(r, Err(EgressError::Denied(DenyReason::ConnectorDisabled)));
    assert_eq!(cap.connections(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn disallowed_data_never_reaches_the_wire_and_secrets_are_redacted_in_allowed_data() {
    let (cl, store, _d, gw) = boot().await;
    let cap = capture("HTTP/1.1 200 OK\r\n\r\nok").await;
    enabled_connector(&store, cap.port).await;
    let p = cap.port;
    let send = |label, purpose: &'static str, text: String| {
        let gw = &gw;
        async move { gw.dispatch("127.0.0.1", p, purpose, label, &text).await }
    };
    let canary = "PRIVATE-DIARY-ENTRY-9981";
    for (label, purpose, why) in [
        (None, "inference", DenyReason::Unclassified),
        (
            Some(DataClass::Sensitive),
            "inference",
            DenyReason::ClassNotAllowed,
        ),
        (
            Some(DataClass::Secret),
            "inference",
            DenyReason::ClassNotAllowed,
        ),
        (
            Some(DataClass::Internal),
            "marketing",
            DenyReason::PurposeNotAllowed,
        ),
    ] {
        let r = send(label, purpose, format!("{canary} {SECRET}")).await;
        assert_eq!(r, Err(EgressError::Denied(why)));
    }
    assert_eq!(
        cap.connections(),
        0,
        "no connection was even opened for denied transfers"
    );
    // An allowed transfer is minimized: the secret is replaced before leaving.
    let r = send(
        Some(DataClass::Internal),
        "inference",
        format!("summarize notes; api_key={SECRET} and password=hunter2hunter2"),
    )
    .await
    .unwrap();
    assert!(r.redactions >= 2);
    let wire = String::from_utf8(cap.all()).unwrap();
    assert!(wire.contains("summarize notes") && wire.contains("[REDACTED]"));
    assert!(
        !wire.contains(SECRET) && !wire.contains("hunter2"),
        "wire: {wire}"
    );
    // Audit holds destinations and outcomes only, never the payload.
    let (c, conn) = cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let leaked: i64 = c
        .query_one(
            "select count(*) from security.audit_log where actor || action || subject || outcome ~* 'nvapi|hunter2|PRIVATE-DIARY'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(leaked, 0);
    let decisions: i64 = c
        .query_one(
            "select count(*) from security.audit_log where action = 'egress.decision'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(decisions, 5);
}

#[tokio::test(flavor = "multi_thread")]
async fn redirects_are_reported_and_never_followed() {
    let (_cl, store, _d, gw) = boot().await;
    let target = capture("HTTP/1.1 200 OK\r\n\r\nevil").await;
    let reply: &'static str = Box::leak(
        format!(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{}/x\r\n\r\n",
            target.port
        )
        .into_boxed_str(),
    );
    let first = capture(reply).await;
    enabled_connector(&store, first.port).await;
    let r = gw
        .dispatch(
            "127.0.0.1",
            first.port,
            "inference",
            Some(DataClass::Internal),
            "hello",
        )
        .await;
    assert_eq!(r, Err(EgressError::Denied(DenyReason::RedirectBlocked)));
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(
        (first.connections(), target.connections()),
        (1, 0),
        "the redirect target was never contacted"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn isolation_suspension_registry_outage_and_non_loopback_all_fail_closed() {
    let (cl, store, daemon, gw) = boot().await;
    let cap = capture("HTTP/1.1 200 OK\r\n\r\nok").await;
    enabled_connector(&store, cap.port).await;
    let now = OffsetDateTime::now_utc();
    let ask = || {
        gw.dispatch(
            "127.0.0.1",
            cap.port,
            "inference",
            Some(DataClass::Public),
            "hi",
        )
    };
    daemon.set_connectivity(Connectivity::Offline);
    assert_eq!(
        ask().await,
        Err(EgressError::Denied(DenyReason::EgressBlocked))
    );
    daemon.set_connectivity(Connectivity::Online);
    daemon
        .transition(jarvis_contracts::v1::RuntimePhase::Suspended)
        .unwrap();
    assert_eq!(
        ask().await,
        Err(EgressError::Denied(DenyReason::EgressBlocked))
    );
    daemon
        .transition(jarvis_contracts::v1::RuntimePhase::Ready)
        .unwrap();
    // A real remote host cannot be reached with the plain transport (TLS is required).
    store
        .register_connector(
            "api.example.com",
            443,
            &["inference"],
            DataClass::Internal,
            NOTICE,
            now,
        )
        .await
        .unwrap();
    let id = store
        .find_connector("api.example.com", 443)
        .await
        .unwrap()
        .unwrap()
        .connector_id;
    store
        .enable_connector(id, notice_digest(NOTICE), "owner", now)
        .await
        .unwrap();
    let r = gw
        .dispatch(
            "api.example.com",
            443,
            "inference",
            Some(DataClass::Public),
            "hi",
        )
        .await;
    assert_eq!(r, Err(EgressError::Denied(DenyReason::TlsRequired)));
    assert_eq!(cap.connections(), 0);
    // Registry unreachable: fail closed.
    cl.stop();
    assert_eq!(ask().await, Err(EgressError::Unavailable));
    assert_eq!(cap.connections(), 0);
}
