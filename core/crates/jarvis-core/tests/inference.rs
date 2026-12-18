//! Inference gateway end to end against a real PostgreSQL and a PROTOCOL FIXTURE server.
//!
//! The fixture is a real TCP server speaking the OpenAI-compatible streaming protocol (chunked SSE,
//! 429 + Retry-After, cut streams, malformed events). It is a test double for the provider wire
//! format only: nothing here claims to be a live NVIDIA NIM or Claude call (see REQ-INF-001).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use jarvis_core::Daemon;
use jarvis_core::egress::{Gateway, LoopbackTcp};
use jarvis_core::http::Endpoint;
use jarvis_core::inference::{Answer, Binding, InferRequest, InferenceGateway, Message, Outcome};
use jarvis_domain::identity::IdentityDoc;
use jarvis_domain::inference::{Complexity, CostMode, ModelProfile, Price, Provider, Registry};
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

#[derive(Clone)]
enum Mode {
    /// Stream these deltas, then usage, then [DONE].
    Ok(&'static [&'static str]),
    TooMany(u64),
    CutAfter(&'static [&'static str]),
    Malformed,
    Redirect(String),
    /// Send one delta, then stall forever.
    Hang,
    /// Like `Ok` but only after a delay (so reservations overlap).
    Slow(&'static [&'static str]),
}

struct Fixture {
    port: u16,
    seen: Arc<Mutex<Vec<(String, String)>>>,
}

impl Fixture {
    fn connections(&self) -> usize {
        self.seen.lock().unwrap().len()
    }

    fn wire(&self) -> String {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|(h, b)| format!("{h}\n{b}"))
            .collect()
    }
}

fn chunk(data: &str) -> String {
    format!("{:x}\r\n{data}\r\n", data.len())
}

fn delta(t: &str) -> String {
    chunk(&format!(
        "data: {}\n\n",
        serde_json::json!({"choices":[{"delta":{"content":t}}]})
    ))
}

async fn fixture(mode: Mode) -> Fixture {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s2 = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = l.accept().await else {
                return;
            };
            let (mode, seen) = (mode.clone(), s2.clone());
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
                let body = String::from_utf8_lossy(&buf[head_end..]).into_owned();
                seen.lock().unwrap().push((head, body));
                let sse = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
                let usage = chunk(&format!(
                    "data: {}\n\n",
                    serde_json::json!({"choices":[],"usage":{"prompt_tokens":100000,"completion_tokens":20000}})
                ));
                match mode {
                    Mode::Ok(ts) | Mode::Slow(ts) => {
                        if matches!(mode, Mode::Slow(_)) {
                            tokio::time::sleep(Duration::from_millis(400)).await;
                        }
                        let _ = c.write_all(sse.as_bytes()).await;
                        for t in ts {
                            let _ = c.write_all(delta(t).as_bytes()).await;
                        }
                        let _ = c.write_all(usage.as_bytes()).await;
                        let _ = c.write_all(chunk("data: [DONE]\n\n").as_bytes()).await;
                        let _ = c.write_all(b"0\r\n\r\n").await;
                    }
                    Mode::TooMany(s) => {
                        let _ = c.write_all(format!("HTTP/1.1 429 Too Many Requests\r\nRetry-After: {s}\r\nContent-Length: 0\r\n\r\n").as_bytes()).await;
                    }
                    Mode::CutAfter(ts) => {
                        let _ = c.write_all(sse.as_bytes()).await;
                        for t in ts {
                            let _ = c.write_all(delta(t).as_bytes()).await;
                        }
                        // Connection dropped without [DONE] and without the final chunk.
                    }
                    Mode::Malformed => {
                        let _ = c.write_all(sse.as_bytes()).await;
                        let _ = c.write_all(delta("Hel").as_bytes()).await;
                        let _ = c.write_all(chunk("data: {not json\n\n").as_bytes()).await;
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                    Mode::Redirect(to) => {
                        let _ = c.write_all(format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n").as_bytes()).await;
                    }
                    Mode::Hang => {
                        let _ = c.write_all(sse.as_bytes()).await;
                        let _ = c.write_all(delta("Hel").as_bytes()).await;
                        tokio::time::sleep(Duration::from_secs(30)).await;
                    }
                }
            });
        }
    });
    Fixture { port, seen }
}

fn model(p: Provider, id: &str, class: DataClass, free: bool, q: u8) -> ModelProfile {
    ModelProfile {
        provider: p,
        model_id: id.into(),
        context_tokens: 128_000,
        supports_schema: true,
        max_class: class,
        quality: q,
        latency_ms: 0,
        verified_free: free,
        available: true,
    }
}

fn ep(port: u16) -> Endpoint {
    Endpoint {
        host: "127.0.0.1".into(),
        port,
        path: "/v1/chat/completions".into(),
        tls: false,
        api_key: Some("test-key-not-a-secret-1234".into()),
    }
}

const NOTICE: &str =
    "Provider may retain prompts for up to 30 days; copies already sent cannot be recalled.";

struct Rig {
    cl: Cluster,
    store: Store,
    daemon: Arc<Daemon>,
    gw: InferenceGateway,
}

/// `ports` = (local, nim, claude); `None` leaves that model unbound.
async fn rig(ports: (Option<u16>, Option<u16>, Option<u16>), nim_free: bool) -> Rig {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 24).unwrap();
    let daemon = Daemon::new(store.clone(), Arc::new(Real), None);
    daemon.start().await.unwrap();
    let now = OffsetDateTime::now_utc();
    store
        .register_principal("owner", PrincipalKind::OwnerDevice, now)
        .await
        .unwrap();
    let mut bindings = Vec::new();
    for (id, port, remote) in [
        ("local-small", ports.0, false),
        ("nim-big", ports.1, true),
        ("claude-x", ports.2, true),
    ] {
        let Some(port) = port else { continue };
        bindings.push(Binding {
            model_id: id.into(),
            endpoint: ep(port),
        });
        if remote {
            let cid = store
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
            store
                .enable_connector(cid, notice_digest(NOTICE), "owner", now)
                .await
                .unwrap();
        }
    }
    let registry = Registry {
        version: 3,
        models: vec![
            model(
                Provider::Local,
                "local-small",
                DataClass::Sensitive,
                true,
                40,
            ),
            model(Provider::Nim, "nim-big", DataClass::Internal, nim_free, 90),
            model(Provider::Claude, "claude-x", DataClass::Internal, false, 99),
        ],
    };
    let identity = IdentityDoc {
        display_name: "Jarvis".into(),
        tone: "concise".into(),
        preferences: vec![],
    };
    let egress = Arc::new(Gateway::new(daemon.clone(), Arc::new(LoopbackTcp)));
    let gw = InferenceGateway::new(daemon.clone(), egress, registry, bindings, Some(identity));
    Rig {
        cl,
        store,
        daemon,
        gw,
    }
}

fn req(id: &str, text: &str, label: Option<DataClass>, cx: Complexity) -> InferRequest {
    InferRequest {
        request_id: id.into(),
        messages: vec![Message {
            role: "user",
            content: text.into(),
        }],
        label,
        purpose: "inference".into(),
        max_output_tokens: Some(256),
        complexity: cx,
        needs_schema: false,
        deadline: Duration::from_secs(5),
        agent_id: Some("agent-1".into()),
        priority: jarvis_domain::queue::Priority::Normal,
    }
}

fn text(a: &Answer) -> &str {
    match &a.outcome {
        Outcome::Complete { text } => text,
        Outcome::Incomplete { partial, .. } => partial,
    }
}

async fn usage_rows(r: &Rig, sql: &str) -> i64 {
    let (c, conn) = r.cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    c.query_one(sql, &[]).await.unwrap().get(0)
}

#[tokio::test(flavor = "multi_thread")]
async fn complex_task_streams_from_the_remote_model_with_secrets_removed_and_usage_recorded() {
    let nim = fixture(Mode::Ok(&["Hel", "lo ", "world"])).await;
    let r = rig((None, Some(nim.port), None), true).await;
    let secret = "nvapi-AbCdEfGhIjKlMnOpQrStUvWx";
    let a =
        r.gw.infer(&req(
            "q1",
            &format!("summarise this; api_key={secret}"),
            Some(DataClass::Internal),
            Complexity::Complex,
        ))
        .await
        .unwrap();
    assert_eq!(
        a.outcome,
        Outcome::Complete {
            text: "Hello world".into()
        }
    );
    assert_eq!((a.provider, a.registry_version), (Provider::Nim, 3));
    assert_eq!(
        a.reasons[0], "nim-big:route.nim_for_complex",
        "decisions carry reason codes"
    );
    assert_eq!(
        (a.tokens.input, a.tokens.output),
        (Some(100_000), Some(20_000))
    );
    let wire = nim.wire();
    assert!(!wire.contains(secret), "secret never on the wire");
    assert!(
        wire.contains("[REDACTED]") && wire.contains("You are Jarvis"),
        "identity block and redaction applied"
    );
    assert!(
        wire.to_lowercase()
            .contains("authorization: bearer test-key-not-a-secret-1234"),
        "key only in the header"
    );
    assert!(
        !nim.seen.lock().unwrap()[0]
            .1
            .contains("test-key-not-a-secret"),
        "key never in the body"
    );
    // Ledger: one attempt, provider reported, known zero charge for the free tier.
    let s = r
        .store
        .usage_summary(
            OffsetDateTime::now_utc() - time::Duration::minutes(1),
            OffsetDateTime::now_utc() + time::Duration::minutes(1),
        )
        .await
        .unwrap();
    assert_eq!(
        (
            s.attempts,
            s.input_tokens,
            s.output_tokens,
            s.unknown_usage,
            s.calculated_nano
        ),
        (1, 100_000, 20_000, 0, 0)
    );
    // Audit and ledger never contain the key or the secret.
    assert_eq!(usage_rows(&r, "select count(*) from security.audit_log where actor || action || subject || outcome ~* 'test-key|nvapi'").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn restricted_or_unclassified_context_never_reaches_a_remote_provider() {
    let (local, nim) = (
        fixture(Mode::Ok(&["local answer"])).await,
        fixture(Mode::Ok(&["remote"])).await,
    );
    let r = rig((Some(local.port), Some(nim.port), None), true).await;
    // Sensitive context on a COMPLEX task still goes local only, whatever NIM's quality score.
    let a =
        r.gw.infer(&req(
            "s1",
            "my diary",
            Some(DataClass::Sensitive),
            Complexity::Complex,
        ))
        .await
        .unwrap();
    assert_eq!((a.provider, text(&a)), (Provider::Local, "local answer"));
    assert!(
        a.reasons
            .iter()
            .any(|x| x == "nim-big:route.excluded.privacy_class")
    );
    assert_eq!(nim.connections(), 0);
    // Unclassified payloads are refused everywhere: nothing is contacted at all.
    let u =
        r.gw.infer(&req("s2", "hello", None, Complexity::Simple))
            .await
            .unwrap_err();
    assert!(u.reasons.iter().any(|x| x == "request:egress.unclassified"));
    // Secret class has no eligible model.
    assert!(
        r.gw.infer(&req(
            "s3",
            "key",
            Some(DataClass::Secret),
            Complexity::Simple
        ))
        .await
        .is_err()
    );
    assert_eq!((local.connections(), nim.connections()), (1, 0));
    // Egress closed (isolated): remote excluded, local keeps working (REQ-VIS-005 shape).
    r.daemon
        .set_connectivity(jarvis_contracts::v1::Connectivity::Offline);
    let a =
        r.gw.infer(&req(
            "s4",
            "hi",
            Some(DataClass::Public),
            Complexity::Complex,
        ))
        .await
        .unwrap();
    assert_eq!(a.provider, Provider::Local);
    assert_eq!(nim.connections(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_429_degrades_to_local_or_reports_unavailable_without_a_retry_storm_or_paid_fallback() {
    let (nim, claude) = (
        fixture(Mode::TooMany(30)).await,
        fixture(Mode::Ok(&["paid"])).await,
    );
    let local = fixture(Mode::Ok(&["local fallback"])).await;
    let r = rig((Some(local.port), Some(nim.port), Some(claude.port)), true).await;
    let a =
        r.gw.infer(&req(
            "c1",
            "plan my week",
            Some(DataClass::Internal),
            Complexity::Complex,
        ))
        .await
        .unwrap();
    assert_eq!((a.provider, text(&a)), (Provider::Local, "local fallback"));
    assert_eq!(nim.connections(), 1);
    // The cooldown is honoured: the next request does not even try NIM.
    let b =
        r.gw.infer(&req(
            "c2",
            "and again",
            Some(DataClass::Internal),
            Complexity::Complex,
        ))
        .await
        .unwrap();
    assert_eq!(b.provider, Provider::Local);
    assert_eq!(
        nim.connections(),
        1,
        "no retry while Retry-After is in force"
    );
    // Free-only: Claude is never contacted, even with a key bound and everything else down.
    assert_eq!(claude.connections(), 0);
    let outcomes = usage_rows(
        &r,
        "select count(*) from inference.usage where outcome = 'rate_limited' and provider = 'nim'",
    )
    .await;
    assert_eq!(outcomes, 1, "the 429 attempt is accounted for");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stream_with_no_visible_text_is_not_an_answer_the_next_model_is_tried() {
    // The provider finishes cleanly but sends no content (a reasoning model that used its whole budget thinking).
    let nim = fixture(Mode::Ok(&[])).await;
    let claude = fixture(Mode::Ok(&["paid"])).await;
    let local = fixture(Mode::Ok(&["local answer"])).await;
    let r = rig((Some(local.port), Some(nim.port), Some(claude.port)), true).await;
    let a =
        r.gw.infer(&req(
            "e1",
            "plan my week",
            Some(DataClass::Internal),
            Complexity::Complex,
        ))
        .await
        .unwrap();
    assert_eq!((a.provider, text(&a)), (Provider::Local, "local answer"));
    assert_eq!(nim.connections(), 1, "the empty provider was tried once");
    assert_eq!(claude.connections(), 0, "free-only: never a paid fallback");
    assert!(a.reasons.iter().any(|x| x.ends_with(":empty_output")));
    // With nothing else able to answer, the result is explicit: never an empty "complete" reply.
    let alone = fixture(Mode::Ok(&[])).await;
    let r2 = rig((None, Some(alone.port), None), true).await;
    let e = r2
        .gw
        .infer(&req(
            "e2",
            "plan my week",
            Some(DataClass::Internal),
            Complexity::Complex,
        ))
        .await;
    assert!(e.is_err(), "an empty stream must not become a final answer");
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_free_alternative_the_result_is_explicitly_unavailable_not_paid_not_fabricated() {
    let (nim, claude) = (
        fixture(Mode::TooMany(30)).await,
        fixture(Mode::Ok(&["paid"])).await,
    );
    let r = rig((None, Some(nim.port), Some(claude.port)), true).await;
    let _ =
        r.gw.infer(&req(
            "u1",
            "x",
            Some(DataClass::Internal),
            Complexity::Complex,
        ))
        .await;
    let u =
        r.gw.infer(&req(
            "u2",
            "x",
            Some(DataClass::Internal),
            Complexity::Complex,
        ))
        .await
        .unwrap_err();
    assert!(
        u.retry_after_ms.is_some() || u.reasons.iter().any(|x| x.contains("quota_exhausted")),
        "{u:?}"
    );
    assert!(
        u.reasons
            .iter()
            .any(|x| x == "claude-x:route.excluded.claude_not_opted_in"),
        "{u:?}"
    );
    assert_eq!(claude.connections(), 0, "denied before network dispatch");
    // An endpoint that is not verified free is excluded: no fee verification, no dispatch.
    let nim2 = fixture(Mode::Ok(&["x"])).await;
    let r2 = rig((None, Some(nim2.port), None), false).await;
    let u = r2
        .gw
        .infer(&req(
            "u3",
            "x",
            Some(DataClass::Internal),
            Complexity::Complex,
        ))
        .await
        .unwrap_err();
    assert!(
        u.reasons
            .iter()
            .any(|x| x == "nim-big:route.excluded.not_free")
    );
    assert_eq!(nim2.connections(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn broken_malformed_stalled_cancelled_and_redirected_streams_are_explicit_never_complete() {
    for (name, mode, why) in [
        ("cut", Mode::CutAfter(&["Hel", "lo"]), "stream_broken"),
        ("malformed", Mode::Malformed, "malformed"),
    ] {
        let nim = fixture(mode).await;
        let r = rig((None, Some(nim.port), None), true).await;
        let a =
            r.gw.infer(&req(
                name,
                "x",
                Some(DataClass::Internal),
                Complexity::Complex,
            ))
            .await
            .unwrap();
        let Outcome::Incomplete { partial, why: got } = &a.outcome else {
            panic!("{name}: must be incomplete: {:?}", a.outcome)
        };
        assert!(partial.starts_with("Hel"), "{name}");
        assert!(*got == why || *got == "stream_ended_early", "{name}: {got}");
        assert_eq!(
            usage_rows(
                &r,
                "select count(*) from inference.usage where outcome = 'incomplete'"
            )
            .await,
            1,
            "{name}"
        );
    }
    // Stalled provider: the deadline ends it with the partial text and an explicit reason.
    let nim = fixture(Mode::Hang).await;
    let r = rig((None, Some(nim.port), None), true).await;
    let mut q = req("hang", "x", Some(DataClass::Internal), Complexity::Complex);
    q.deadline = Duration::from_millis(500);
    let a = r.gw.infer(&q).await.unwrap();
    assert_eq!(
        a.outcome,
        Outcome::Incomplete {
            partial: "Hel".into(),
            why: "timeout"
        }
    );
    // Cancelled stream: accounted once as cancelled, usage unknown (not zero).
    let nim = fixture(Mode::Hang).await;
    let r = Arc::new(rig((None, Some(nim.port), None), true).await);
    let r2 = r.clone();
    let task = tokio::spawn(async move {
        r2.gw
            .infer(&req(
                "cancel",
                "x",
                Some(DataClass::Internal),
                Complexity::Complex,
            ))
            .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    r.gw.cancel_all();
    let a = task.await.unwrap().unwrap();
    assert_eq!(
        a.outcome,
        Outcome::Incomplete {
            partial: "Hel".into(),
            why: "cancelled"
        }
    );
    assert_eq!(usage_rows(&r, "select count(*) from inference.usage where outcome = 'cancelled' and input_tokens is null").await, 1);
    // A redirect is never followed.
    let target = fixture(Mode::Ok(&["evil"])).await;
    let nim = fixture(Mode::Redirect(format!(
        "http://127.0.0.1:{}/x",
        target.port
    )))
    .await;
    let r = rig((None, Some(nim.port), None), true).await;
    assert!(
        r.gw.infer(&req(
            "redir",
            "x",
            Some(DataClass::Internal),
            Complexity::Complex
        ))
        .await
        .is_err()
    );
    assert_eq!(target.connections(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn claude_runs_only_after_opt_in_with_atomic_reservations_and_exact_settlement() {
    let claude = fixture(Mode::Slow(&["paid ", "answer"])).await;
    let r = Arc::new(rig((None, None, Some(claude.port)), true).await);
    let now = OffsetDateTime::now_utc();
    let url = "https://platform.claude.com/docs/en/about-claude/pricing";
    // Key bound, registry knows Claude, nothing else configured: still denied (free only).
    let mut q = req(
        "p0",
        "hello",
        Some(DataClass::Internal),
        Complexity::Complex,
    );
    q.max_output_tokens = Some(26_000);
    assert!(r.gw.infer(&q).await.is_err());
    assert_eq!(claude.connections(), 0);
    // Opt in with budgets and a reviewed price: 26k output tokens at $15/M ~= $0.39 worst case per call.
    r.store
        .add_price_revision(
            Provider::Claude,
            "claude-x",
            now - time::Duration::days(1),
            url,
            &Price {
                input: 3_000,
                output: 15_000,
                cache_read: None,
                cache_write: None,
            },
            now,
        )
        .await
        .unwrap();
    r.store
        .set_cost_policy(
            "owner",
            CostMode::ClaudeOptIn,
            1_000_000_000,
            600_000_000,
            Some("claude-x"),
            now,
        )
        .await
        .unwrap();
    let mut tasks = Vec::new();
    for i in 0..6 {
        let r = r.clone();
        let mut q = req(
            &format!("p{i}"),
            "hello",
            Some(DataClass::Internal),
            Complexity::Complex,
        );
        q.max_output_tokens = Some(26_000);
        tasks.push(tokio::spawn(async move { r.gw.infer(&q).await }));
    }
    let (mut served, mut denied) = (0, 0);
    for t in tasks {
        match t.await.unwrap() {
            Ok(a) => {
                assert_eq!((a.provider, text(&a)), (Provider::Claude, "paid answer"));
                served += 1;
            }
            Err(u) => {
                assert!(
                    u.reasons
                        .iter()
                        .any(|x| x.contains("cost.monthly_exceeded")),
                    "{u:?}"
                );
                denied += 1;
            }
        }
    }
    assert_eq!(
        (served, denied),
        (2, 4),
        "two reservations fit in the budget, the rest are denied before dispatch"
    );
    assert_eq!(claude.connections(), 2);
    // Settlement: 100k in at $3/M + 20k out at $15/M = $0.60 each, capped at the 0.39+ hold... the
    // hold is the worst case, so the charge is min(actual, hold).
    let (reserved, spent) = r.store.budget_state().await.unwrap();
    assert_eq!(reserved, 0);
    assert!(spent > 0 && spent <= 2 * 600_000_000, "{spent}");
    let s = r
        .store
        .usage_summary(
            now - time::Duration::minutes(1),
            now + time::Duration::minutes(1),
        )
        .await
        .unwrap();
    assert_eq!(
        (s.attempts, s.calculated_nano),
        (2, 1_200_000_000),
        "ledger keeps the full calculated charge per attempt"
    );
    let _ = r.cl.config();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn every_attempt_of_concurrent_agents_with_retries_is_accounted_exactly_once() {
    let nim = fixture(Mode::TooMany(30)).await;
    let local = fixture(Mode::Ok(&["done"])).await;
    let r = Arc::new(rig((Some(local.port), Some(nim.port), None), true).await);
    let mut tasks = Vec::new();
    for i in 0..6 {
        let r = r.clone();
        let mut q = req(
            &format!("multi-{i}"),
            "go",
            Some(DataClass::Internal),
            Complexity::Complex,
        );
        q.agent_id = Some(format!("agent-{}", i % 3));
        tasks.push(tokio::spawn(async move { r.gw.infer(&q).await.unwrap() }));
    }
    for t in tasks {
        assert_eq!(t.await.unwrap().provider, Provider::Local);
    }
    // Attempts that reached NIM got 429 (rate_limited); each request finished on local.
    let attempts = usage_rows(&r, "select count(*) from inference.attempt").await;
    let usage = usage_rows(&r, "select count(*) from inference.usage").await;
    assert_eq!(
        attempts, usage,
        "no attempt without a ledger row and no row without an attempt"
    );
    assert_eq!(usage_rows(&r, "select count(*) from inference.usage where provider = 'local' and outcome = 'completed'").await, 6);
    assert_eq!(
        usage_rows(&r, "select count(distinct agent_id) from inference.usage").await,
        3
    );
    let nim_rows = usage_rows(
        &r,
        "select count(*) from inference.usage where provider = 'nim'",
    )
    .await;
    assert_eq!(nim_rows, i64::try_from(nim.connections()).unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_total_provider_outage_leaves_deterministic_workflows_running() {
    // NIM is bound to a port nothing listens on; there is no local model either.
    let dead = {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port()
    };
    let r = rig((None, Some(dead), None), true).await;
    let u =
        r.gw.infer(&req(
            "out",
            "x",
            Some(DataClass::Internal),
            Complexity::Complex,
        ))
        .await
        .unwrap_err();
    assert!(
        u.reasons.iter().any(|x| x == "nim-big:failed"),
        "explicit unavailable, not fabricated: {u:?}"
    );
    // A deterministic run/task workflow still completes through the Core.
    let now = OffsetDateTime::now_utc();
    let run = r.store.create_run("owner", now).await.unwrap();
    r.store
        .add_task(run, "fs.append_line", 3, now)
        .await
        .unwrap();
    let claim = r
        .store
        .claim_task("w1", time::Duration::seconds(30), now)
        .await
        .unwrap()
        .unwrap();
    r.store
        .complete_attempt(
            claim.attempt_id,
            claim.fencing_token,
            jarvis_store::AttemptOutcome::Succeeded,
            now,
        )
        .await
        .unwrap();
    assert_eq!(r.store.run_state(run).await.unwrap().unwrap(), "SUCCEEDED");
    // With the database down, dispatch is refused and the gateway reports unavailable (fail closed).
    r.cl.stop();
    assert!(
        r.store
            .claim_task("w2", time::Duration::seconds(30), now)
            .await
            .is_err()
    );
    assert!(
        r.gw.infer(&req(
            "out2",
            "x",
            Some(DataClass::Internal),
            Complexity::Complex
        ))
        .await
        .is_err()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn bounded_concurrency_serves_by_priority_and_never_starves_background_work() {
    use jarvis_domain::queue::Priority;
    // One slot; every call takes ~400 ms (Slow fixture), so the others queue behind the holder.
    let local = fixture(Mode::Slow(&["ok"])).await;
    let Rig {
        cl,
        store,
        daemon,
        gw,
    } = rig((Some(local.port), None, None), true).await;
    let r = Arc::new(Rig {
        cl,
        store,
        daemon,
        gw: gw.with_gate(1, Duration::from_secs(60)),
    });
    let order = Arc::new(Mutex::new(Vec::<String>::new()));
    let mut tasks = Vec::new();
    for (name, prio, delay) in [
        ("holder", Priority::Normal, 0u64),
        ("low", Priority::Background, 100),
        ("hi1", Priority::Interactive, 150),
        ("hi2", Priority::Interactive, 200),
    ] {
        let (r, order) = (r.clone(), order.clone());
        tasks.push(tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            let mut q = req(name, "x", Some(DataClass::Public), Complexity::Simple);
            q.priority = prio;
            q.deadline = Duration::from_secs(20);
            let a = r.gw.infer(&q).await;
            assert!(a.is_ok(), "{name}: {a:?}");
            order.lock().unwrap().push(name.into());
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    let got = order.lock().unwrap().clone();
    assert_eq!(
        got,
        ["holder", "hi1", "hi2", "low"],
        "interactive work jumps the queue, background is still served"
    );
    // A waiter whose deadline passes in the queue gets an explicit unavailable, and nothing is dispatched for it.
    let before = local.connections();
    let busy = {
        let r = r.clone();
        tokio::spawn(async move {
            r.gw.infer(&req(
                "busy",
                "x",
                Some(DataClass::Public),
                Complexity::Simple,
            ))
            .await
        })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut q = req("late", "x", Some(DataClass::Public), Complexity::Simple);
    q.deadline = Duration::from_millis(150);
    let u = r.gw.infer(&q).await.unwrap_err();
    assert!(u.reasons.iter().any(|x| x == "queue_deadline"), "{u:?}");
    assert!(busy.await.unwrap().is_ok());
    assert_eq!(
        local.connections(),
        before + 1,
        "only the running request was dispatched"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn swapping_the_model_preserves_the_approved_identity_block_byte_for_byte() {
    let (nim, local) = (
        fixture(Mode::Ok(&["a"])).await,
        fixture(Mode::Ok(&["b"])).await,
    );
    let r = rig((Some(local.port), Some(nim.port), None), true).await;
    r.gw.infer(&req(
        "id-1",
        "hi",
        Some(DataClass::Public),
        Complexity::Complex,
    ))
    .await
    .unwrap();
    r.gw.infer(&req(
        "id-2",
        "hi",
        Some(DataClass::Public),
        Complexity::Simple,
    ))
    .await
    .unwrap();
    let system = |f: &Fixture| -> String {
        let body = f.seen.lock().unwrap()[0].1.clone();
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        v["messages"][0]["content"].as_str().unwrap().to_owned()
    };
    assert_eq!(
        system(&nim),
        system(&local),
        "NIM and the local model receive the identical identity block"
    );
    assert!(
        system(&nim).starts_with("You are Jarvis")
            && system(&nim).contains("do not claim consciousness")
    );
}
