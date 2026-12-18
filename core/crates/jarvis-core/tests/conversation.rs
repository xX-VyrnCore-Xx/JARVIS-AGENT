//! Conversation ledger through the real `jarvis-core` binary, real gRPC and real PostgreSQL
//! (REQ-CNV-001, REQ-PROD-001, REQ-UX-004, REQ-CNV-002). Two independent gRPC clients stand in for
//! two native clients; the Core is SIGKILLed and restarted between turns.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    AskRequest, CreateConversationRequest, ListTurnsRequest, ReadyRequest,
    conversation_service_client::ConversationServiceClient,
    health_service_client::HealthServiceClient,
};
use jarvis_domain::Effect;
use jarvis_store::{PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
use tokio::net::UnixStream;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

fn spawn_core(cl: &Cluster, sock: &Path, keys: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
        .arg("--socket")
        .arg(sock)
        .arg("--pg-socket-dir")
        .arg(cl.dir())
        .args(["--pg-user", "jarvis", "--lease-ttl-secs", "3"])
        .arg("--key-file")
        .arg(keys)
        .stdout(Stdio::null())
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

fn ask(p: &str, conv: &str, id: &str, text: &str) -> AskRequest {
    AskRequest {
        principal_id: p.into(),
        conversation_id: conv.into(),
        client_turn_id: id.into(),
        text: text.into(),
    }
}

fn list(p: &str, conv: &str, after: u64) -> ListTurnsRequest {
    ListTurnsRequest {
        principal_id: p.into(),
        conversation_id: conv.into(),
        after_seq: after,
        limit: 100,
    }
}

async fn sql(cl: &Cluster, q: &str) -> String {
    let (c, conn) = cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    c.query_one(q, &[]).await.unwrap().get::<_, String>(0)
}

#[tokio::test(flavor = "multi_thread")]
async fn two_clients_share_one_ordered_ledger_across_a_core_restart_without_duplicates() {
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
    let store = Store::connect(&cl.config(), 4).unwrap();
    store.migrate().await.unwrap();
    let t = OffsetDateTime::now_utc();
    store
        .register_principal("dev1", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    store
        .register_principal("other", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    for a in [
        "conversation.create",
        "conversation.ask",
        "conversation.read",
    ] {
        store.add_rule("dev1", a, Effect::Allow, t).await.unwrap();
    }
    store
        .add_rule("other", "conversation.create", Effect::Allow, t)
        .await
        .unwrap();

    let mut core = spawn_core(&cl, &sock, &keys);
    let mac = ConversationServiceClient::new(connect(&sock).await);
    let win = ConversationServiceClient::new(connect(&sock).await);
    let (mut mac, mut win) = (mac, win);
    let conv = mac
        .create(CreateConversationRequest {
            principal_id: "dev1".into(),
            title: "shared".into(),
            classification: String::new(),
        })
        .await
        .unwrap()
        .into_inner()
        .conversation_id;

    // Speak on one client, continue by text on the other, in one thread of context.
    let a = mac
        .ask(ask("dev1", &conv, "mac-1", "che ore sono?"))
        .await
        .unwrap()
        .into_inner();
    assert!(
        a.assistant_turn
            .as_ref()
            .unwrap()
            .content
            .starts_with("Sono le"),
        "{a:?}"
    );
    assert_eq!(a.assistant_turn.as_ref().unwrap().path, "deterministic");
    let b = win
        .ask(ask("dev1", &conv, "win-1", "Apri il file notes/old.txt"))
        .await
        .unwrap()
        .into_inner();
    let bt = b.assistant_turn.unwrap();
    assert_eq!(
        bt.status, "unavailable",
        "no file tool exists yet: stated plainly, not faked"
    );
    assert!(bt.content.contains("unavailable"), "{}", bt.content);
    let c = mac
        .ask(ask("dev1", &conv, "mac-2", "cancellalo"))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        c.assistant_turn.unwrap().status,
        "unavailable",
        "the reference resolved to notes/old.txt, then the missing capability is reported"
    );
    let d = win
        .ask(ask("dev1", &conv, "win-2", "delete it"))
        .await
        .unwrap()
        .into_inner();
    // "it" now has a single recent target again, so it resolves (and the capability is unavailable), not a guess between two files.
    assert_eq!(d.assistant_turn.unwrap().status, "unavailable");
    let amb = mac
        .ask(ask("dev1", &conv, "mac-3", "cancella tutto"))
        .await
        .unwrap()
        .into_inner();
    assert!(
        amb.assistant_turn.unwrap().content.contains("Quale"),
        "ambiguous destructive request asks first"
    );

    // Reconnect replay: the same client_turn_id returns the same turns and executes nothing.
    let replay = win
        .ask(ask("dev1", &conv, "win-1", "Apri il file notes/old.txt"))
        .await
        .unwrap()
        .into_inner();
    assert!(replay.duplicate);
    assert_eq!(
        replay.user_turn.unwrap().turn_id,
        b.user_turn.unwrap().turn_id
    );
    // 10 concurrent retries of one turn create exactly one user turn.
    let mut tasks = Vec::new();
    for _ in 0..10 {
        let mut cl2 = mac.clone();
        let (conv,) = (conv.clone(),);
        tasks.push(tokio::spawn(async move {
            cl2.ask(ask("dev1", &conv, "mac-4", "che ore sono?"))
                .await
                .unwrap()
                .into_inner()
        }));
    }
    let mut fresh = 0;
    for t in tasks {
        if !t.await.unwrap().duplicate {
            fresh += 1;
        }
    }
    assert_eq!(fresh, 1);

    let before = win.list(list("dev1", &conv, 0)).await.unwrap().into_inner();
    let seqs: Vec<u64> = before.turns.iter().map(|t| t.seq).collect();
    assert_eq!(
        seqs,
        (1..=12).collect::<Vec<u64>>(),
        "gapless, ordered: 6 user turns + 6 replies"
    );
    assert!(
        before
            .turns
            .iter()
            .enumerate()
            .all(|(i, t)| t.role == if i % 2 == 0 { "user" } else { "assistant" })
    );

    // Encrypted at rest, and other principals cannot read it.
    let stored = sql(
        &cl,
        "select string_agg(encode(content, 'escape'), '|') from core.turn",
    )
    .await;
    assert!(
        !stored.contains("notes/old.txt") && !stored.contains("che ore"),
        "turns are sealed at rest"
    );

    let mut other = ConversationServiceClient::new(connect(&sock).await);
    assert!(
        other.list(list("other", &conv, 0)).await.is_err(),
        "no read grant"
    );
    assert!(other.ask(ask("ghost", &conv, "x", "hi")).await.is_err());

    // SIGKILL, restart: the same ordered ledger comes back and the next turn continues the sequence.
    core.kill().unwrap();
    core.wait().unwrap();
    let mut core = spawn_core(&cl, &sock, &keys);
    let mut mac = ConversationServiceClient::new(connect(&sock).await);
    let after = mac.list(list("dev1", &conv, 0)).await.unwrap().into_inner();
    assert_eq!(after.turns, before.turns, "identical after restart");
    let resumed = mac
        .list(list("dev1", &conv, 10))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        resumed.turns.iter().map(|t| t.seq).collect::<Vec<_>>(),
        [11, 12],
        "resume from a cursor"
    );
    let again = mac
        .ask(ask("dev1", &conv, "mac-1", "che ore sono?"))
        .await
        .unwrap()
        .into_inner();
    assert!(
        again.duplicate,
        "a client replaying after the restart does not duplicate"
    );
    let next = mac
        .ask(ask("dev1", &conv, "mac-5", "set a timer for ten minutes"))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(next.user_turn.unwrap().seq, 13);
    assert_eq!(next.assistant_turn.unwrap().seq, 14);
    // Arithmetic is a fixed rule: exact, repeatable, and no model is involved (REQ-RSN-001).
    for id in ["mac-6", "mac-7"] {
        let sum = mac
            .ask(ask("dev1", &conv, id, "quanto fa 12*(3+4)?"))
            .await
            .unwrap()
            .into_inner()
            .assistant_turn
            .unwrap();
        assert_eq!(
            (sum.path.as_str(), sum.content.as_str()),
            ("deterministic", "12*(3+4) = 84")
        );
    }
    core.kill().unwrap();
    core.wait().unwrap();
}

/// A weather or Wikipedia request in plain words is answered by the Core itself (never the model): refused without the
/// grant, explained when the connector is not enabled, and nothing is sent in either case (ADR-044).
#[tokio::test(flavor = "multi_thread")]
async fn plain_word_lookups_obey_the_policy_gate_and_the_connector_switch() {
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
    let store = Store::connect(&cl.config(), 4).unwrap();
    store.migrate().await.unwrap();
    let t = OffsetDateTime::now_utc();
    store
        .register_principal("dev1", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    for a in ["conversation.create", "conversation.ask"] {
        store.add_rule("dev1", a, Effect::Allow, t).await.unwrap();
    }
    let mut core = spawn_core(&cl, &sock, &keys);
    let mut c = ConversationServiceClient::new(connect(&sock).await);
    let conv = c
        .create(CreateConversationRequest {
            principal_id: "dev1".into(),
            title: "lookups".into(),
            classification: String::new(),
        })
        .await
        .unwrap()
        .into_inner()
        .conversation_id;
    let say = |id: &'static str, text: &'static str| ask("dev1", &conv, id, text);
    let denied = c
        .ask(say("w-1", "Che tempo fa a Roma?"))
        .await
        .unwrap()
        .into_inner()
        .assistant_turn
        .unwrap();
    assert_eq!(denied.path, "deterministic");
    assert!(
        denied.content.contains("Non ho il permesso"),
        "{}",
        denied.content
    );

    store
        .add_rule("dev1", "tool.weather.now", Effect::Allow, t)
        .await
        .unwrap();
    let off = c
        .ask(say("w-2", "Che tempo fa a Roma?"))
        .await
        .unwrap()
        .into_inner()
        .assistant_turn
        .unwrap();
    assert_eq!(off.path, "deterministic");
    assert!(off.content.contains("non è attiva"), "{}", off.content);
    core.kill().unwrap();
    core.wait().unwrap();
}
