//! The headset's client library against the real remote listener: real TCP + TLS 1.3, real PostgreSQL, real daemon.
//! A wrong pinned fingerprint never connects, a device that is not paired reads nothing, pairing is single-use, and the
//! facts come from the Core's own answer.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    ControlAction, ControlRequest, control_service_client::ControlServiceClient,
};
use jarvis_core::Daemon;
use jarvis_domain::{Clock, Effect};
use jarvis_link::{LinkError, connect, facts, pair};
use jarvis_store::Store;
use jarvis_testkit::Cluster;
use jarvis_tls::{Identity, server_config};
use time::OffsetDateTime;
use tokio::net::UnixStream;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

struct Real;
impl Clock for Real {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

async fn owner(sock: std::path::PathBuf) -> Channel {
    Endpoint::try_from("http://[::]:50051")
        .unwrap()
        .connect_with_connector(service_fn(move |_| {
            let p = sock.clone();
            async move { Ok::<_, std::io::Error>(TokioIo::new(UnixStream::connect(p).await?)) }
        }))
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_headset_pairs_once_and_reads_only_what_the_owner_allowed() {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 8).unwrap();
    let daemon = Daemon::new(store.clone(), Arc::new(Real), None);
    daemon.start().await.unwrap();
    let sock = cl.dir().join("core.sock");
    let id = Identity::generate("jarvis-core").unwrap();
    let pin = id.fingerprint();
    let listener = jarvis_core::remote::bind("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let tls = server_config(&id).unwrap();
    let (d1, s1) = (daemon.clone(), sock.clone());
    tokio::spawn(async move { d1.serve(&s1, std::future::pending::<()>()).await.unwrap() });
    let d2 = daemon.clone();
    tokio::spawn(async move {
        d2.serve_remote(listener, tls, std::future::pending::<()>())
            .await
            .unwrap()
    });
    for _ in 0..100 {
        if UnixStream::connect(&sock).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let headset = Identity::generate("quest").unwrap();

    // A wrong pinned fingerprint is refused before anything is sent.
    let wrong = connect(addr, &headset, [7; 32]).await;
    assert!(matches!(wrong, Err(LinkError::Connect(_))), "{wrong:?}");

    let ch = connect(addr, &headset, pin).await.unwrap();
    // Not paired yet: the Core answers nothing.
    assert!(matches!(facts(ch.clone()).await, Err(LinkError::Status(_))));
    assert!(matches!(
        pair(ch.clone(), "not-a-code").await,
        Err(LinkError::Status(_))
    ));

    // The owner, on the Core host, issues a one-time code.
    let mut ctl = ControlServiceClient::new(owner(sock.clone()).await);
    let code = ctl
        .apply(ControlRequest {
            action: ControlAction::CreatePairing as i32,
            principal_id: "quest-1".into(),
            reason: String::new(),
        })
        .await
        .unwrap()
        .into_inner()
        .pairing_code;
    let principal = pair(ch.clone(), &code).await.unwrap();
    assert_eq!(principal, "quest-1");
    // The code is single-use.
    let again = connect(addr, &Identity::generate("other").unwrap(), pin)
        .await
        .unwrap();
    assert!(matches!(
        pair(again, &code).await,
        Err(LinkError::Status(_))
    ));

    // Paired is not allowed: the facts need the owner's `system.read` rule.
    assert!(matches!(facts(ch.clone()).await, Err(LinkError::Status(_))));
    store
        .add_rule(
            &principal,
            "system.read",
            Effect::Allow,
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    let f = facts(ch).await.unwrap();
    assert!(f.database_ok, "{f:?}");
    assert_eq!(f.pending_approvals, 0);
    assert!(!f.autonomy_suspended);
}
