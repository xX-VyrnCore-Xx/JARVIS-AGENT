//! The loopback owner listener used where Unix sockets do not exist (Windows, ADR-049): only a call carrying the
//! bearer token is the owner; no token, a wrong token and a non-loopback listener are all refused.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use jarvis_contracts::v1::{LiveRequest, health_service_client::HealthServiceClient};
use jarvis_core::Daemon;
use jarvis_domain::SystemClock;
use jarvis_store::Store;
use jarvis_testkit::Cluster;
use tonic::metadata::MetadataValue;
use tonic::transport::Endpoint;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef";

async fn live(port: u16, token: Option<&str>) -> Result<(), tonic::Code> {
    let ch = Endpoint::try_from(format!("http://127.0.0.1:{port}"))
        .unwrap()
        .connect()
        .await
        .unwrap();
    let mut c = HealthServiceClient::new(ch);
    let mut req = tonic::Request::new(LiveRequest {});
    if let Some(t) = token {
        req.metadata_mut().insert(
            "authorization",
            MetadataValue::try_from(format!("Bearer {t}")).unwrap(),
        );
    }
    c.live(req).await.map(|_| ()).map_err(|e| e.code())
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_bearer_token_makes_a_loopback_caller_the_owner() {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 4).unwrap();
    let daemon = Daemon::new(store, Arc::new(SystemClock), None);
    daemon.start().await.unwrap();

    // A listener that is not loopback, or a short token, is refused before serving anything.
    let open = tokio::net::TcpListener::bind("0.0.0.0:0").await.unwrap();
    assert!(
        daemon
            .serve_loopback(open, TOKEN, std::future::pending::<()>())
            .await
            .is_err()
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    assert!(
        daemon
            .serve_loopback(listener, "short", std::future::pending::<()>())
            .await
            .is_err()
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stop, rx) = tokio::sync::oneshot::channel::<()>();
    let d = daemon.clone();
    let task = tokio::spawn(async move {
        d.serve_loopback(listener, TOKEN, async {
            let _ = rx.await;
        })
        .await
        .unwrap();
    });

    assert_eq!(live(port, None).await, Err(tonic::Code::Unauthenticated));
    assert_eq!(
        live(port, Some("wrong-wrong-wrong-wrong-wrong-wrong-wrong")).await,
        Err(tonic::Code::Unauthenticated)
    );
    assert_eq!(live(port, Some(TOKEN)).await, Ok(()));

    let _ = stop.send(());
    task.await.unwrap();
}
