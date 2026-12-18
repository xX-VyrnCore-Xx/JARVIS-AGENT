//! `weather.now` against a REAL loopback HTTP server (ADR-044): nothing is sent unless the
//! connector is registered AND enabled by the owner, secrets and bad places never leave, and the
//! coordinates that do leave are rounded.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};

use jarvis_core::Daemon;
use jarvis_core::weather::{Endpoints, NOTICE, PURPOSE};
use jarvis_domain::{Clock, DataClass};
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

const GEO: &str =
    r#"{"results":[{"name":"Roma","country":"Italia","latitude":41.8947,"longitude":12.4839}]}"#;
const FORECAST: &str = r#"{"current":{"temperature_2m":18.4,"apparent_temperature":17.0,"relative_humidity_2m":62,"precipitation":0.0,"wind_speed_10m":11.2,"weather_code":2}}"#;

/// Answers geocoding and forecast requests and records every request line.
async fn server(geo: &'static str) -> (u16, Arc<Mutex<Vec<String>>>) {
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
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match c.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                let line = text.lines().next().unwrap_or_default().to_owned();
                let body = if line.contains("/v1/forecast") {
                    FORECAST
                } else {
                    geo
                };
                s3.lock().unwrap().push(line);
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = c.write_all(reply.as_bytes()).await;
            });
        }
    });
    (port, seen)
}

async fn boot() -> (Cluster, Store, Arc<Daemon>) {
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
    (cl, store, daemon)
}

async fn register(store: &Store, port: u16, enable: bool) {
    let now = OffsetDateTime::now_utc();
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
}

fn eps(port: u16) -> Endpoints {
    Endpoints {
        geo_host: "127.0.0.1".into(),
        api_host: "127.0.0.1".into(),
        port,
        tls: false,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn weather_is_fetched_only_through_an_enabled_connector_and_leaks_nothing_else() {
    let (_cl, store, d) = boot().await;
    let (port, seen) = server(GEO).await;

    // Registered but not enabled: refused, nothing sent.
    register(&store, port, false).await;
    assert_eq!(
        d.weather_with(&eps(port), "Roma").await,
        Err("egress_denied")
    );
    assert!(seen.lock().unwrap().is_empty());
    drop(store);

    // A second daemon over a fresh cluster with the connector enabled.
    let (_cl2, store2, d2) = boot().await;
    let (port2, seen2) = server(GEO).await;
    register(&store2, port2, true).await;
    let text = d2.weather_with(&eps(port2), "Roma").await.unwrap();
    assert!(
        text.contains("Roma, Italia: parzialmente nuvoloso, 18.4 °C"),
        "{text}"
    );
    let lines = seen2.lock().unwrap().clone();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].starts_with("GET /v1/search?name=Roma&"),
        "{}",
        lines[0]
    );
    // The coordinates are rounded to two decimals before they leave.
    assert!(
        lines[1].contains("latitude=41.89&longitude=12.48"),
        "{}",
        lines[1]
    );
    assert!(!lines[1].contains("41.8947"));

    // Bad places never reach the wire; a key-shaped one is redacted by the gateway and then refused.
    let before = seen2.lock().unwrap().len();
    assert_eq!(
        d2.weather_with(&eps(port2), "a&b=c").await,
        Err("invalid_place")
    );
    assert_eq!(d2.weather_with(&eps(port2), "").await, Err("invalid_place"));
    assert_eq!(
        d2.weather_with(&eps(port2), "nvapi-AbCdEfGhIjKlMnOpQrStUvWx")
            .await,
        Err("invalid_place")
    );
    assert_eq!(seen2.lock().unwrap().len(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_place_is_reported_and_no_forecast_is_requested() {
    let (_cl, store, d) = boot().await;
    let (port, seen) = server(r#"{"results":[]}"#).await;
    register(&store, port, true).await;
    assert_eq!(
        d.weather_with(&eps(port), "Atlantide").await,
        Err("place_not_found")
    );
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn wikipedia_search_needs_an_enabled_connector_and_refuses_bad_phrases() {
    let (_cl, store, d) = boot().await;
    let (port, seen) = server(GEO).await;
    // Not registered: refused, nothing sent.
    assert_eq!(
        d.wiki_with("127.0.0.1", port, false, "Turing").await,
        Err("egress_denied")
    );
    let now = OffsetDateTime::now_utc();
    let id = store
        .register_connector(
            "127.0.0.1",
            port,
            &[jarvis_core::wiki::PURPOSE],
            DataClass::Internal,
            jarvis_core::wiki::NOTICE,
            now,
        )
        .await
        .unwrap();
    store
        .enable_connector(id, notice_digest(jarvis_core::wiki::NOTICE), "owner", now)
        .await
        .unwrap();
    assert_eq!(
        d.wiki_with("127.0.0.1", port, false, "a&b").await,
        Err("invalid_query")
    );
    assert!(seen.lock().unwrap().is_empty());
    // The fake answers with a geocoding body: valid HTTP but no search results.
    assert_eq!(
        d.wiki_with("127.0.0.1", port, false, "Turing").await,
        Err("no_results")
    );
    let lines = seen.lock().unwrap().clone();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("srsearch=Turing"), "{}", lines[0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn news_headlines_come_only_from_an_enabled_connector() {
    const RSS: &str = "<rss><channel><title>Feed</title><item><title><![CDATA[Uno]]></title></item><item><title>Due &amp; tre</title></item></channel></rss>";
    let (_cl, store, d) = boot().await;
    let (port, seen) = server(RSS).await;
    assert_eq!(
        d.news_with("127.0.0.1", port, false).await,
        Err("egress_denied")
    );
    assert!(seen.lock().unwrap().is_empty());
    let now = OffsetDateTime::now_utc();
    let id = store
        .register_connector(
            "127.0.0.1",
            port,
            &[jarvis_core::news::PURPOSE],
            DataClass::Internal,
            jarvis_core::news::NOTICE,
            now,
        )
        .await
        .unwrap();
    store
        .enable_connector(id, notice_digest(jarvis_core::news::NOTICE), "owner", now)
        .await
        .unwrap();
    let text = d.news_with("127.0.0.1", port, false).await.unwrap();
    assert_eq!(text, "- Uno\n- Due & tre\nFonte: ANSA.");
    assert_eq!(seen.lock().unwrap().len(), 1);
}
