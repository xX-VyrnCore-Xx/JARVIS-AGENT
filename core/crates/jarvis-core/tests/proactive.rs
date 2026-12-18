//! The proactive engine (ADR-042) against a stand-in Telegram Bot API and real PostgreSQL: the morning brief and event
//! reminders go out once, only to the allow-listed ids, and never while the owner's kill switch is on. The calendar is given
//! as data: what is under test is the decision and the delivery, not Google.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};

use jarvis_core::Daemon;
use jarvis_core::proactive::{
    Config, State, anomaly_tick, learn_tick, security_snapshot, security_tick, tick,
};
use jarvis_core::telegram;
use jarvis_domain::Clock;
use jarvis_domain::proactive::Upcoming;
use jarvis_store::{PrincipalKind, Store};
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

/// A Bot API that records every `sendMessage` body.
async fn bot_api(seen: Arc<Mutex<Vec<String>>>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                return;
            };
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let n = s.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
                        continue;
                    };
                    let head = String::from_utf8_lossy(&buf[..p]).to_lowercase();
                    let len: usize = head
                        .lines()
                        .find_map(|l| {
                            l.strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if buf.len() >= p + 4 + len {
                        let text = String::from_utf8_lossy(&buf).into_owned();
                        let body = text[p + 4..].to_owned();
                        if text.contains("/sendMessage") {
                            seen.lock().unwrap().push(body);
                        }
                        let ok = r#"{"ok":true,"result":{}}"#;
                        let _ = s
                            .write_all(
                                format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{ok}",
                                    ok.len()
                                )
                                .as_bytes(),
                            )
                            .await;
                        return;
                    }
                }
            });
        }
    });
    port
}

fn ev(title: &str, start: i64) -> Upcoming {
    Upcoming {
        id: format!("{start}|{title}"),
        title: title.into(),
        start: Some(start),
        when: String::new(),
    }
}

// 2026-12-18 07:30 UTC = 08:30 at UTC+1.
const T: i64 = 1_797_579_000;
const TZ: i64 = 60;

#[tokio::test(flavor = "multi_thread")]
async fn the_brief_and_the_reminders_go_out_once_and_never_while_autonomy_is_suspended() {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 4).unwrap();
    let d = Daemon::new(store.clone(), Arc::new(Real), None);
    d.start().await.unwrap();
    let t = OffsetDateTime::now_utc();
    store
        .register_principal("owner", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let port = bot_api(seen.clone()).await;
    let tg = telegram::Config {
        token: "TEST-TOKEN".into(),
        allowed: vec![11, 22],
        principal: "owner".into(),
        test_port: Some(port),
        poll_secs: 1,
    };
    let cfg = Config {
        brief_at_min: Some(8 * 60),
        remind_lead_secs: Some(15 * 60),
        security: false,
        learn: false,
        tick_secs: 60,
    };
    let events = vec![ev("Dentista", T + 600), ev("Cena", T + 11 * 3_600)];
    let mut st = State::default();
    let texts = || -> Vec<String> {
        seen.lock()
            .unwrap()
            .iter()
            .map(|b| {
                serde_json::from_str::<serde_json::Value>(b).unwrap()["text"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect()
    };
    let ids = || -> Vec<i64> {
        seen.lock()
            .unwrap()
            .iter()
            .map(|b| {
                serde_json::from_str::<serde_json::Value>(b).unwrap()["chat_id"]
                    .as_i64()
                    .unwrap()
            })
            .collect()
    };

    // A calendar that cannot be read sends nothing and spends nothing: the next try still can.
    tick(&d, &cfg, &tg, &mut st, T, TZ, async || None).await;
    assert!(texts().is_empty());

    // Brief plus the reminder for the event in ten minutes, each to both allowed ids.
    let e = events.clone();
    tick(&d, &cfg, &tg, &mut st, T, TZ, async || Some(e)).await;
    let all = texts();
    assert_eq!(all.len(), 4, "{all:?}");
    assert!(
        all[0].starts_with("Buongiorno. Oggi in calendario:") && all[0].contains("19:30"),
        "{}",
        all[0]
    );
    assert!(all[0].contains("Dentista") && all[0].contains("Cena"));
    assert_eq!(all[2], "Tra 10 min (08:40): Dentista");
    let mut who = ids();
    who.sort_unstable();
    assert_eq!(who, vec![11, 11, 22, 22]);

    // A Core restart forgets nothing that was announced: a fresh state loaded from the database repeats neither the brief
    // nor the reminder.
    let mut after_restart = State::load(&d, T).await;
    let e = events.clone();
    tick(&d, &cfg, &tg, &mut after_restart, T + 30, TZ, async || {
        Some(e)
    })
    .await;
    assert_eq!(texts().len(), 4, "{:?}", texts());

    // The same minute again, and a minute later: nothing new.
    let e = events.clone();
    tick(&d, &cfg, &tg, &mut st, T, TZ, async || Some(e)).await;
    let e = events.clone();
    tick(&d, &cfg, &tg, &mut st, T + 60, TZ, async || Some(e)).await;
    assert_eq!(texts().len(), 4);

    // The kill switch holds everything back, including a reminder that would otherwise be due.
    store.suspend_autonomy("owner", t).await.unwrap();
    let mut st2 = State::default();
    let later = vec![ev("Riunione", T + 3_600 + 600)];
    tick(&d, &cfg, &tg, &mut st2, T + 3_600, TZ, async || Some(later)).await;
    assert_eq!(texts().len(), 4, "suspended: nothing is sent");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_paired_device_is_reported_once_and_the_first_reading_is_only_a_baseline() {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 4).unwrap();
    let d = Daemon::new(store.clone(), Arc::new(Real), None);
    d.start().await.unwrap();
    let t = OffsetDateTime::now_utc();
    store
        .register_principal("owner", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let port = bot_api(seen.clone()).await;
    let tg = telegram::Config {
        token: "TEST-TOKEN".into(),
        allowed: vec![11],
        principal: "owner".into(),
        test_port: Some(port),
        poll_secs: 1,
    };
    let cfg = Config {
        brief_at_min: None,
        remind_lead_secs: None,
        security: true,
        learn: false,
        tick_secs: 60,
    };
    let mut st = State::default();
    let count = || seen.lock().unwrap().len();

    // Baseline: a healthy Core says nothing.
    security_tick(&d, &cfg, &tg, &mut st, T, TZ, async || {
        security_snapshot(&d).await
    })
    .await;
    assert_eq!(count(), 0);

    // Nothing changed: still nothing, and a reading inside the interval is not even taken.
    security_tick(&d, &cfg, &tg, &mut st, T + 700, TZ, async || {
        security_snapshot(&d).await
    })
    .await;
    assert_eq!(count(), 0);

    // A reading that shows a new device is announced once.
    let mut with_device = security_snapshot(&d).await.unwrap();
    with_device.active_devices.insert("abc123def456".into());
    security_tick(&d, &cfg, &tg, &mut st, T + 1_400, TZ, async || {
        Some(with_device.clone())
    })
    .await;
    assert_eq!(count(), 1);
    let body: serde_json::Value = serde_json::from_str(&seen.lock().unwrap()[0]).unwrap();
    assert!(
        body["text"]
            .as_str()
            .unwrap()
            .contains("Nuovo dispositivo abbinato: abc123def456")
    );
    security_tick(&d, &cfg, &tg, &mut st, T + 2_100, TZ, async || {
        Some(with_device.clone())
    })
    .await;
    assert_eq!(count(), 1, "the same state is not announced again");

    // A store that cannot be read concludes nothing.
    security_tick(&d, &cfg, &tg, &mut st, T + 2_800, TZ, async || None).await;
    assert_eq!(count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_that_keeps_failing_becomes_one_stored_proposal_and_one_notice() {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 4).unwrap();
    let d = Daemon::new(store.clone(), Arc::new(Real), None);
    d.start().await.unwrap();
    let t = OffsetDateTime::from_unix_timestamp(T).unwrap();
    store
        .register_principal("owner", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let port = bot_api(seen.clone()).await;
    let tg = telegram::Config {
        token: "TEST-TOKEN".into(),
        allowed: vec![11],
        principal: "owner".into(),
        test_port: Some(port),
        poll_secs: 1,
    };
    let cfg = Config {
        brief_at_min: None,
        remind_lead_secs: None,
        security: false,
        learn: true,
        tick_secs: 60,
    };
    // Three failures of one tool, one of another, and a success: only the first is a pattern.
    for (tool, end) in [
        ("calendar.event.create", "FAILED"),
        ("calendar.event.create", "FAILED"),
        ("calendar.event.create", "FAILED"),
        ("file.write", "FAILED"),
        ("file.write", "SUCCEEDED"),
    ] {
        let run = store
            .create_tool_run(
                &jarvis_store::NewRun {
                    principal: "owner",
                    tool,
                    target: "-",
                    params_digest: [7; 32],
                    risk: "high",
                    expect_sha256: None,
                    state: "READY",
                },
                t,
            )
            .await
            .unwrap();
        store
            .transition_tool_run(run, "READY", "RUNNING", None, None, t)
            .await
            .unwrap();
        store
            .transition_tool_run(run, "RUNNING", end, None, Some("http 500"), t)
            .await
            .unwrap();
    }
    let mut st = State::default();
    learn_tick(&d, &cfg, &tg, &mut st, T, TZ).await;
    let texts: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|b| {
            serde_json::from_str::<serde_json::Value>(b).unwrap()["text"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(texts.len(), 1, "{texts:?}");
    assert!(texts[0].contains("calendar.event.create") && texts[0].contains("3 volte"));
    assert!(texts[0].contains("non ho cambiato nulla"));

    // Looked at again later the same day: the same tool is not announced twice.
    learn_tick(&d, &cfg, &tg, &mut st, T + 4_000, TZ).await;
    assert_eq!(seen.lock().unwrap().len(), 1);

    // The kill switch holds it back.
    store.suspend_autonomy("owner", t).await.unwrap();
    let mut st2 = State::default();
    learn_tick(&d, &cfg, &tg, &mut st2, T, TZ).await;
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_burst_of_refusals_and_a_missing_backup_are_reported_once() {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 4).unwrap();
    let d = Daemon::new(store.clone(), Arc::new(Real), None);
    d.start().await.unwrap();
    let t = OffsetDateTime::from_unix_timestamp(T).unwrap();
    store
        .register_principal("owner", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let port = bot_api(seen.clone()).await;
    let tg = telegram::Config {
        token: "TEST-TOKEN".into(),
        allowed: vec![11],
        principal: "owner".into(),
        test_port: Some(port),
        poll_secs: 1,
    };
    let cfg = Config {
        brief_at_min: None,
        remind_lead_secs: None,
        security: true,
        learn: false,
        tick_secs: 60,
    };
    let at = OffsetDateTime::from_unix_timestamp(T - 60).unwrap();
    for _ in 0..12 {
        store
            .audit_decision(
                "tablet",
                "tool.fs.write",
                jarvis_domain::Decision::DenyDefault,
                at,
            )
            .await
            .unwrap();
    }
    for _ in 0..3 {
        store
            .audit_decision(
                "owner",
                "tool.fs.read",
                jarvis_domain::Decision::DenyDefault,
                at,
            )
            .await
            .unwrap();
    }
    let texts = || -> Vec<String> {
        seen.lock()
            .unwrap()
            .iter()
            .map(|b| {
                serde_json::from_str::<serde_json::Value>(b).unwrap()["text"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect()
    };
    let mut st = State::default();
    anomaly_tick(&d, &cfg, &tg, &mut st, T, TZ).await;
    let first = texts();
    assert_eq!(first.len(), 2, "{first:?}");
    assert!(
        first
            .iter()
            .any(|x| x.contains("12 richieste rifiutate") && x.contains("tablet"))
    );
    assert!(first.iter().any(|x| x.contains("Nessun backup")));
    assert!(
        !first.iter().any(|x| x.contains("owner")),
        "3 refusals are not a burst"
    );

    // Later in the same hour and day: nothing new, and a recorded backup silences the other notice for good.
    anomaly_tick(&d, &cfg, &tg, &mut st, T + 700, TZ).await;
    assert_eq!(texts().len(), 2);
    store
        .audit(
            &jarvis_store::AuditEvent {
                actor: "core",
                action: "backup.created",
                subject: "backup",
                outcome: "ok",
            },
            OffsetDateTime::from_unix_timestamp(T + 800).unwrap(),
        )
        .await
        .unwrap();
    let mut fresh = State::default();
    anomaly_tick(&d, &cfg, &tg, &mut fresh, T + 1_400, TZ).await;
    assert_eq!(
        texts().len(),
        2,
        "no burst in the window and a recent backup"
    );
}
