//! `web.search` against a REAL loopback HTTP server (ADR-050): nothing is sent unless the connector is registered AND
//! enabled by the owner, a bad phrase never leaves, and the key travels only as the bearer of the one request.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};

use jarvis_core::Daemon;
use jarvis_core::websearch::{NOTICE, PURPOSE, WebSearch};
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

const KEY: &str = "tvly-0123456789abcdef0123456789";
const ANSWER: &str = r#"{"results":[{"title":"Alan Turing","url":"https://it.wikipedia.org/wiki/Alan_Turing","content":"Matematico britannico"}]}"#;

/// Answers every request and records the whole request (headers and body).
async fn server(status: &'static str) -> (u16, Arc<Mutex<Vec<String>>>) {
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
                loop {
                    match c.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let want = head
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if body.len() >= want {
                            break;
                        }
                    }
                }
                s3.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf).into_owned());
                let body = if status.starts_with("200") {
                    ANSWER
                } else {
                    "{}"
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = c.write_all(reply.as_bytes()).await;
            });
        }
    });
    (port, seen)
}

async fn boot(port: u16) -> (Cluster, Store, Arc<Daemon>) {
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
    let dir = std::env::temp_dir().join(format!("jarvis-ws-{port}"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("key");
    std::fs::write(&file, KEY).unwrap();
    jarvis_crypto::fsperm::restrict_file(&file).unwrap();
    daemon.set_web_search(
        WebSearch::from_file(&file)
            .unwrap()
            .at("127.0.0.1", port, false),
    );
    (cl, store, daemon)
}

async fn enable(store: &Store, port: u16) {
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
    store
        .enable_connector(id, notice_digest(NOTICE), "owner", now)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn web_search_goes_out_only_when_enabled_and_carries_the_key_once() {
    let (port, seen) = server("200 OK").await;
    let (_cl, store, d) = boot(port).await;
    assert_eq!(d.web_search_now("Alan Turing").await, Err("egress_denied"));
    assert!(seen.lock().unwrap().is_empty());
    enable(&store, port).await;
    assert_eq!(d.web_search_now("a&b").await, Err("invalid_query"));
    assert!(seen.lock().unwrap().is_empty());
    let text = d.web_search_now("Alan Turing").await.unwrap();
    assert!(
        text.contains("Alan Turing (it.wikipedia.org): Matematico britannico"),
        "{text}"
    );
    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].starts_with("POST /search "), "{}", reqs[0]);
    assert!(reqs[0].contains(&format!("Bearer {KEY}")), "{}", reqs[0]);
    assert!(reqs[0].contains(r#""query":"Alan Turing""#), "{}", reqs[0]);
    assert!(!text.contains(KEY));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rejected_key_or_quota_is_a_stable_reason() {
    let (port, _) = server("401 Unauthorized").await;
    let (_cl, store, d) = boot(port).await;
    enable(&store, port).await;
    assert_eq!(
        d.web_search_now("Turing").await,
        Err("web_search_key_rejected")
    );
    let (port, _) = server("429 Too Many Requests").await;
    let (_cl2, store2, d2) = boot(port).await;
    enable(&store2, port).await;
    assert_eq!(d2.web_search_now("Turing").await, Err("web_search_quota"));
}
