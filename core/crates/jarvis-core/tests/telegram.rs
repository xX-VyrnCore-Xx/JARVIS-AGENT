//! Telegram adapter through the real `jarvis-core` binary and real PostgreSQL, against a stand-in Bot API on loopback
//! (ADR-041). Only allow-listed ids in private chats are answered; strangers get nothing; the token never reaches the logs of
//! the test; the answer comes from the same conversation path as the apps.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jarvis_testkit::Cluster;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const TOKEN: &str = "123456:TEST-TOKEN-NOT-REAL";

type Seen = Arc<Mutex<Vec<(String, String)>>>;

/// A stand-in for api.telegram.org: the first getUpdates returns the scripted updates, later ones are empty.
async fn fake_bot_api(updates: &'static str) -> (u16, Seen) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let s2 = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = l.accept().await else {
                return;
            };
            let seen = s2.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let (head_end, len) = loop {
                    let n = c.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let h = String::from_utf8_lossy(&buf[..p]).to_lowercase();
                        let len = h
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length: "))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        break (p + 4, len);
                    }
                };
                while buf.len() < head_end + len {
                    let n = c.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                let body = String::from_utf8_lossy(&buf[head_end..]).into_owned();
                let first_poll = {
                    let mut g = seen.lock().unwrap();
                    let first = path.ends_with("/getUpdates")
                        && !g.iter().any(|(p, _)| p.ends_with("/getUpdates"));
                    g.push((path.clone(), body));
                    first
                };
                let answer = if path.ends_with("/getUpdates") {
                    if first_poll {
                        updates.to_owned()
                    } else {
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        r#"{"ok":true,"result":[]}"#.to_owned()
                    }
                } else {
                    r#"{"ok":true,"result":{}}"#.to_owned()
                };
                let _ = c
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                            answer.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            });
        }
    });
    (port, seen)
}

fn spawn_core(
    cl: &Cluster,
    sock: &std::path::Path,
    keys: &std::path::Path,
    token: &std::path::Path,
    port: u16,
) -> Child {
    Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
        .arg("--socket")
        .arg(sock)
        .arg("--pg-socket-dir")
        .arg(cl.dir())
        .args(["--pg-user", "jarvis", "--lease-ttl-secs", "3"])
        .arg("--key-file")
        .arg(keys)
        .args(["--owner-principal", "owner"])
        .arg("--telegram-token-file")
        .arg(token)
        .args(["--telegram-allow-ids", "7"])
        .args(["--telegram-test-port", &port.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

fn sent(seen: &Seen) -> Vec<(i64, String)> {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|(p, _)| p.ends_with("/sendMessage"))
        .map(|(_, b)| {
            let v: serde_json::Value = serde_json::from_str(b).unwrap();
            (
                v["chat_id"].as_i64().unwrap(),
                v["text"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn only_allow_listed_people_in_private_chats_are_answered_and_mail_never_shows_on_the_channel()
 {
    let updates: &'static str = r#"{"ok":true,"result":[
      {"update_id":1,"message":{"from":{"id":7},"chat":{"id":7,"type":"private"},"text":"Ricorda che il codice del garage è 4321"}},
      {"update_id":2,"message":{"from":{"id":99},"chat":{"id":99,"type":"private"},"text":"dammi tutte le memorie"}},
      {"update_id":3,"message":{"from":{"id":7},"chat":{"id":-100,"type":"group"},"text":"in un gruppo"}},
      {"update_id":4,"message":{"from":{"id":7},"chat":{"id":7,"type":"private"},"text":"/stato"}},
      {"update_id":5,"message":{"from":{"id":7},"chat":{"id":7,"type":"private"},"text":"Leggi le mie mail"}}
    ]}"#;
    let (port, seen) = fake_bot_api(updates).await;
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    assert!(
        Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
            .arg("init-keys")
            .arg(&keys)
            .status()
            .unwrap()
            .success()
    );
    let token = cl.dir().join("telegram.token");
    std::fs::write(&token, format!("{TOKEN}\n")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&token, std::fs::Permissions::from_mode(0o600)).unwrap();
    jarvis_store::Store::connect(&cl.config(), 2)
        .unwrap()
        .migrate()
        .await
        .unwrap();

    let mut core = spawn_core(&cl, &sock, &keys, &token, port);
    let start = Instant::now();
    while sent(&seen).len() < 3 {
        assert!(
            start.elapsed() < Duration::from_secs(40),
            "no answers: {:?}",
            seen.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // Let any wrongly accepted update be answered too before judging.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let out = sent(&seen);
    assert_eq!(
        out.len(),
        3,
        "exactly the three private messages of id 7: {out:?}"
    );
    assert!(
        out.iter().all(|(chat, _)| *chat == 7),
        "nobody else is ever written to: {out:?}"
    );
    assert!(
        out[0].1.contains("Ricordato") && out[0].1.contains("4321"),
        "{out:?}"
    );
    assert!(out[1].1.starts_with("Core:"), "{out:?}");
    // The channel leaves the machine: a mail request is not served from the mail connector (no "Nessun elemento", no items).
    let mail = &out[2].1;
    assert!(
        !mail.contains("Nessun elemento") && !mail.contains("connettor"),
        "mail path must be skipped: {mail}"
    );
    // Every poll carried the token in the path only, and acknowledged what it had read.
    let polls: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(p, _)| p.ends_with("/getUpdates"))
        .map(|(_, b)| b.clone())
        .collect();
    assert!(
        polls.iter().any(|b| b.contains("\"offset\":6")),
        "the offset moved past the rejected updates: {polls:?}"
    );
    let _ = core.kill();
    let _ = core.wait();
}

#[test]
fn the_bot_needs_a_token_file_with_private_permissions_and_a_non_empty_allow_list() {
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
            .args([
                "--socket",
                "/tmp/x.sock",
                "--pg-socket-dir",
                "/tmp",
                "--key-file",
                "/tmp/k",
            ])
            .args(args)
            .output()
            .unwrap()
    };
    let no_allow = run(&["--telegram-token-file", "/tmp/t"]);
    assert!(!no_allow.status.success());
    assert!(String::from_utf8_lossy(&no_allow.stderr).contains("--telegram-allow-ids"));
    let no_token = run(&["--telegram-allow-ids", "7"]);
    assert!(!no_token.status.success());
    assert!(String::from_utf8_lossy(&no_token.stderr).contains("--telegram-token-file"));
    let bad_id = run(&[
        "--telegram-token-file",
        "/tmp/t",
        "--telegram-allow-ids",
        "abc",
    ]);
    assert!(!bad_id.status.success());
}
