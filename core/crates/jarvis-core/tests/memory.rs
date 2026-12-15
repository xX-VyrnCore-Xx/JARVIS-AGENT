//! M05 acceptance: durable, policy-gated memory through the real `jarvis-core` binary, real gRPC and
//! real PostgreSQL (REQ-MEM-001..004, REQ-RET-002, REQ-RET-004, REQ-LIFE-001). Refusals come first.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    AskRequest, CreateConversationRequest, MemoryCorrectRequest, MemoryExportRequest,
    MemoryForgetRequest, MemoryListRequest, MemorySearchRequest, ReadyRequest, RememberRequest,
    conversation_service_client::ConversationServiceClient,
    health_service_client::HealthServiceClient, memory_service_client::MemoryServiceClient,
};
use jarvis_domain::Effect;
use jarvis_store::{PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
use tokio::net::UnixStream;
use tonic::Code;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

fn spawn_core(cl: &Cluster, sock: &Path, keys: &Path, ws: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_jarvis-core"))
        .arg("--socket")
        .arg(sock)
        .arg("--pg-socket-dir")
        .arg(cl.dir())
        .args(["--pg-user", "jarvis", "--lease-ttl-secs", "3"])
        .arg("--key-file")
        .arg(keys)
        .arg("--workspace-root")
        .arg(ws)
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

fn rem(p: &str, t: &str, scope: &str, class: &str, content: &str) -> RememberRequest {
    RememberRequest {
        principal_id: p.into(),
        memory_type: t.into(),
        scope: scope.into(),
        classification: class.into(),
        content: content.into(),
        source_kind: "owner_stated".into(),
        source_ref: "owner".into(),
        confirmed: false,
        confidence: 0.0,
        valid_until: 0,
        retention_days: 0,
    }
}

fn q(p: &str, query: &str) -> MemorySearchRequest {
    MemorySearchRequest {
        principal_id: p.into(),
        query: query.into(),
        scopes: vec![],
        max_classification: String::new(),
        purpose: String::new(),
        memory_type: String::new(),
        limit: 0,
        token_budget: 0,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn memory_is_gated_filtered_durable_correctable_and_deletable() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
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
    for p in ["owner", "other", "reader", "limited"] {
        store
            .register_principal(p, PrincipalKind::OwnerDevice, t)
            .await
            .unwrap();
    }
    for p in ["owner", "other"] {
        for a in [
            "memory.write",
            "memory.read",
            "memory.correct",
            "memory.delete",
            "memory.export",
            "memory.sensitive",
        ] {
            store.add_rule(p, a, Effect::Allow, t).await.unwrap();
        }
    }
    store
        .add_rule("reader", "memory.read", Effect::Allow, t)
        .await
        .unwrap();
    for a in ["memory.write", "memory.read"] {
        store
            .add_rule("limited", a, Effect::Allow, t)
            .await
            .unwrap();
    }
    let mut core = spawn_core(&cl, &sock, &keys, &ws);
    let mut m = MemoryServiceClient::new(connect(&sock).await);

    // Refusals: no provenance, no scope, bad scope, credential-like text, unapproved sensitive, secret class.
    let mut r = rem(
        "owner",
        "user",
        "global",
        "internal",
        "Preferisco il caffè senza zucchero",
    );
    r.source_ref = String::new();
    assert_eq!(
        m.remember(r).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    for scope in ["", "everywhere", "project:a b"] {
        assert_eq!(
            m.remember(rem("owner", "user", scope, "internal", "x ok"))
                .await
                .unwrap_err()
                .code(),
            Code::InvalidArgument,
            "{scope}"
        );
    }
    assert_eq!(
        m.remember(rem(
            "owner",
            "user",
            "global",
            "internal",
            "la mia password = hunter2"
        ))
        .await
        .unwrap_err()
        .code(),
        Code::InvalidArgument
    );
    assert_eq!(
        m.remember(rem("owner", "user", "global", "secret", "token del conto"))
            .await
            .unwrap_err()
            .code(),
        Code::InvalidArgument
    );
    let mut inferred = rem(
        "owner",
        "user",
        "global",
        "sensitive",
        "forse soffre di allergie",
    );
    inferred.source_kind = "inferred".into();
    inferred.source_ref = "conversation:c1".into();
    assert_eq!(
        m.remember(inferred).await.unwrap_err().code(),
        Code::InvalidArgument,
        "an unapproved sensitive inference is rejected"
    );
    // Policy: a principal without the write right cannot store; one without the sensitive right cannot store sensitive.
    assert_eq!(
        m.remember(rem("reader", "user", "global", "internal", "ciao mondo"))
            .await
            .unwrap_err()
            .code(),
        Code::PermissionDenied
    );
    assert_eq!(
        m.remember(rem(
            "limited",
            "user",
            "global",
            "sensitive",
            "dato riservato"
        ))
        .await
        .unwrap_err()
        .code(),
        Code::PermissionDenied
    );

    // Remember: the owner's facts across scopes and classes, plus another principal's.
    let coffee = m
        .remember(rem(
            "owner",
            "user",
            "global",
            "internal",
            "Preferisco il caffè senza zucchero",
        ))
        .await
        .unwrap()
        .into_inner();
    assert!(!coffee.duplicate);
    let dup = m
        .remember(rem(
            "owner",
            "user",
            "global",
            "internal",
            "  preferisco il CAFFÈ senza   zucchero ",
        ))
        .await
        .unwrap()
        .into_inner();
    assert!(dup.duplicate && dup.memory_id == coffee.memory_id);
    m.remember(rem(
        "owner",
        "project",
        "project:aurora",
        "internal",
        "Il progetto Aurora usa Rust e PostgreSQL",
    ))
    .await
    .unwrap();
    m.remember(rem(
        "owner",
        "semantic",
        "global",
        "internal",
        "Roma è la capitale d'Italia",
    ))
    .await
    .unwrap();
    let health = m
        .remember(rem(
            "owner",
            "user",
            "global",
            "sensitive",
            "Ho un'allergia alle arachidi",
        ))
        .await
        .unwrap()
        .into_inner();
    m.remember(rem(
        "other",
        "user",
        "global",
        "internal",
        "Preferisco il caffè con tanto zucchero",
    ))
    .await
    .unwrap();
    let mut short = rem(
        "owner",
        "working",
        "task:t1",
        "internal",
        "bozza del caffè per la riunione",
    );
    short.retention_days = 1;
    m.remember(short).await.unwrap();

    // Search filters first: scope, principal, classification and purpose.
    let hit = m
        .search(q("owner", "caffè zucchero"))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        hit.hits.len(),
        1,
        "global scope only, own records only: {:?}",
        hit.hits
    );
    assert_eq!(hit.hits[0].memory_id, coffee.memory_id);
    assert!(
        hit.hits[0].lexical > 0.0
            && hit.hits[0].score > 0.0
            && hit.hits[0].excerpt.contains("zucchero")
    );
    assert!(
        hit.semantic_index.starts_with("unavailable"),
        "no semantic score is ever claimed"
    );
    let mut scoped = q("owner", "database Aurora");
    scoped.scopes = vec!["project:aurora".into()];
    assert_eq!(m.search(scoped).await.unwrap().into_inner().hits.len(), 1);
    assert!(
        m.search(q("owner", "database Aurora"))
            .await
            .unwrap()
            .into_inner()
            .no_result,
        "outside the requested scope"
    );
    assert!(
        m.search(q("owner", "arachidi allergia"))
            .await
            .unwrap()
            .into_inner()
            .no_result,
        "sensitive never reaches a prompt"
    );
    let mut ask_sens = q("owner", "arachidi allergia");
    ask_sens.max_classification = "sensitive".into();
    assert!(
        m.search(ask_sens.clone())
            .await
            .unwrap()
            .into_inner()
            .no_result,
        "a prompt is capped even when more is asked"
    );
    ask_sens.purpose = "owner_view".into();
    assert_eq!(
        m.search(ask_sens.clone()).await.unwrap().into_inner().hits[0].memory_id,
        health.memory_id
    );
    let mut lim = ask_sens.clone();
    lim.principal_id = "limited".into();
    assert_eq!(
        m.search(lim).await.unwrap_err().code(),
        Code::PermissionDenied
    );
    assert_eq!(
        m.search(q("limited", "caffè"))
            .await
            .unwrap()
            .into_inner()
            .candidates,
        0,
        "no leakage across principals"
    );
    // Distinct outcomes: empty query is an error, no match is an empty success.
    assert_eq!(
        m.search(q("owner", "   ")).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    let none = m.search(q("owner", "zzzzzz")).await.unwrap().into_inner();
    assert!(none.no_result && none.hits.is_empty() && none.candidates > 0);
    // Token budget is honoured.
    let mut tight = q("owner", "caffè");
    tight.token_budget = 1;
    assert!(m.search(tight).await.unwrap().into_inner().hits.len() <= 1);

    // Durability: a restart keeps the approved facts (AT-MEM-003).
    core.kill().unwrap();
    core.wait().unwrap();
    let mut core = spawn_core(&cl, &sock, &keys, &ws);
    let mut m = MemoryServiceClient::new(connect(&sock).await);
    assert_eq!(
        m.search(q("owner", "caffè zucchero"))
            .await
            .unwrap()
            .into_inner()
            .hits[0]
            .memory_id,
        coffee.memory_id
    );

    // Content is sealed at rest.
    let (db, conn) = cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let raw: String = db
        .query_one(
            "select encode(content, 'hex') from core.memory where memory_id::text = $1",
            &[&coffee.memory_id],
        )
        .await
        .unwrap()
        .get(0);
    assert!(
        !raw.contains("zucchero"),
        "stored content must not be plaintext"
    );

    // Correct: the new text replaces the old in retrieval; the history keeps the old one.
    let c = m
        .correct(MemoryCorrectRequest {
            principal_id: "owner".into(),
            memory_id: coffee.memory_id.clone(),
            content: "Preferisco il tè al limone".into(),
            reason: "ho cambiato idea".into(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!((c.revision, c.confirmed), (2, true));
    assert!(
        m.search(q("owner", "caffè zucchero"))
            .await
            .unwrap()
            .into_inner()
            .no_result
    );
    assert_eq!(
        m.search(q("owner", "tè limone"))
            .await
            .unwrap()
            .into_inner()
            .hits
            .len(),
        1
    );
    assert_eq!(
        m.correct(MemoryCorrectRequest {
            principal_id: "other".into(),
            memory_id: coffee.memory_id.clone(),
            content: "hacked".into(),
            reason: String::new()
        })
        .await
        .unwrap_err()
        .code(),
        Code::NotFound
    );
    let exp = m
        .export(MemoryExportRequest {
            principal_id: "owner".into(),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(
        exp.json.contains("caffè senza zucchero")
            && exp.json.contains("ho cambiato idea")
            && exp.json.contains("owner_stated")
    );
    assert!(
        !exp.json.contains("tanto zucchero"),
        "another principal's memory is never exported"
    );
    assert!(exp.disclosure.contains("backups"));
    assert_eq!(
        m.export(MemoryExportRequest {
            principal_id: "reader".into()
        })
        .await
        .unwrap_err()
        .code(),
        Code::PermissionDenied
    );

    // Forget: gone from retrieval, list and export; only the id remains, in a tombstone and the audit chain.
    assert_eq!(
        m.forget(MemoryForgetRequest {
            principal_id: "other".into(),
            memory_id: coffee.memory_id.clone()
        })
        .await
        .unwrap_err()
        .code(),
        Code::NotFound
    );
    assert_eq!(
        m.forget(MemoryForgetRequest {
            principal_id: "reader".into(),
            memory_id: coffee.memory_id.clone()
        })
        .await
        .unwrap_err()
        .code(),
        Code::PermissionDenied
    );
    assert!(
        m.forget(MemoryForgetRequest {
            principal_id: "owner".into(),
            memory_id: coffee.memory_id.clone()
        })
        .await
        .unwrap()
        .into_inner()
        .deleted
    );
    assert!(
        m.search(q("owner", "tè limone"))
            .await
            .unwrap()
            .into_inner()
            .no_result
    );
    let list = m
        .list(MemoryListRequest {
            principal_id: "owner".into(),
            scope: "global".into(),
            limit: 0,
        })
        .await
        .unwrap()
        .into_inner();
    assert!(list.records.iter().all(|r| r.memory_id != coffee.memory_id));
    let exp = m
        .export(MemoryExportRequest {
            principal_id: "owner".into(),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(
        !exp.json.contains("tè al limone")
            && !exp.json.contains("caffè senza zucchero")
            && !exp.json.contains("ho cambiato idea")
    );
    assert!(
        store
            .tombstones()
            .await
            .unwrap()
            .iter()
            .any(|t| t.kind == "memory" && t.subject_id == coffee.memory_id)
    );
    assert!(store.verify_audit(None).await.is_ok());
    let leaked: i64 = db
        .query_one("select count(*) from security.audit_log where subject like '%zucchero%' or outcome like '%zucchero%' or subject like '%limone%'", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(leaked, 0, "audit holds ids, never content");
    core.kill().unwrap();
    core.wait().unwrap();

    // A failing store is "unavailable", not "no result" and not an empty success (REQ-RET-004).
    cl.stop();
    let down = m.search(q("owner", "caffè")).await.unwrap_err();
    assert_eq!(down.code(), Code::Unavailable, "{down:?}");
    core.kill().unwrap();
    core.wait().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_remembers_and_recalls_under_the_same_policy() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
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
    for p in ["owner", "chatonly"] {
        store
            .register_principal(p, PrincipalKind::OwnerDevice, t)
            .await
            .unwrap();
        for a in [
            "conversation.create",
            "conversation.ask",
            "conversation.read",
        ] {
            store.add_rule(p, a, Effect::Allow, t).await.unwrap();
        }
    }
    for a in ["memory.write", "memory.read"] {
        store.add_rule("owner", a, Effect::Allow, t).await.unwrap();
    }
    let mut core = spawn_core(&cl, &sock, &keys, &ws);
    let ch = connect(&sock).await;
    let mut chat = ConversationServiceClient::new(ch.clone());
    let mut m = MemoryServiceClient::new(ch);
    let chat0 = chat.clone();
    let ask = |p: &'static str, conv: String, id: &'static str, text: &'static str| {
        let mut c = chat0.clone();
        async move {
            c.ask(AskRequest {
                principal_id: p.into(),
                conversation_id: conv,
                client_turn_id: id.into(),
                text: text.into(),
            })
            .await
            .unwrap()
            .into_inner()
            .assistant_turn
            .unwrap()
        }
    };
    let conv = chat
        .create(CreateConversationRequest {
            principal_id: "owner".into(),
            title: "m".into(),
            classification: String::new(),
        })
        .await
        .unwrap()
        .into_inner()
        .conversation_id;
    let a = ask(
        "owner",
        conv.clone(),
        "1",
        "Ricorda che il mio gatto si chiama Briciola",
    )
    .await;
    assert!(
        a.content.contains("Ricordato") && a.path == "deterministic",
        "{}",
        a.content
    );
    assert!(
        ask(
            "owner",
            conv.clone(),
            "2",
            "Ricorda che il mio gatto si chiama Briciola"
        )
        .await
        .content
        .contains("già")
    );
    let r = ask("owner", conv.clone(), "3", "Cosa ricordi del mio gatto?").await;
    assert!(
        r.content.contains("Briciola") && r.content.contains("owner_stated"),
        "{}",
        r.content
    );
    let none = ask("owner", conv.clone(), "4", "cosa ricordi di astronavi").await;
    assert!(
        none.content.contains("astronavi") && !none.content.contains("Briciola"),
        "{}",
        none.content
    );
    // The same record is visible through the service, with provenance pointing at the conversation.
    let found = m
        .search(MemorySearchRequest {
            principal_id: "owner".into(),
            query: "gatto Briciola".into(),
            scopes: vec![],
            max_classification: String::new(),
            purpose: String::new(),
            memory_type: String::new(),
            limit: 0,
            token_budget: 0,
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(found.hits.len(), 1);
    assert_eq!(found.hits[0].source_ref, format!("conversation:{conv}"));
    // A credential-like fact is refused in chat and never stored.
    let bad = ask(
        "owner",
        conv.clone(),
        "5",
        "Ricorda che la password = hunter2",
    )
    .await;
    assert!(bad.content.contains("Non l'ho salvato"), "{}", bad.content);
    assert!(
        m.search(MemorySearchRequest {
            principal_id: "owner".into(),
            query: "hunter2 password".into(),
            scopes: vec![],
            max_classification: String::new(),
            purpose: String::new(),
            memory_type: String::new(),
            limit: 0,
            token_budget: 0
        })
        .await
        .unwrap()
        .into_inner()
        .no_result
    );
    // Without memory rights chat says so and stores nothing.
    let conv2 = chat
        .create(CreateConversationRequest {
            principal_id: "chatonly".into(),
            title: "c".into(),
            classification: String::new(),
        })
        .await
        .unwrap()
        .into_inner()
        .conversation_id;
    assert!(
        ask("chatonly", conv2.clone(), "6", "Ricorda che amo il jazz")
            .await
            .content
            .contains("permesso")
    );
    let denied = ask("chatonly", conv2, "7", "cosa ricordi di jazz").await;
    assert!(
        denied.content.contains("permesso") || denied.content.contains("not allowed"),
        "{}",
        denied.content
    );
    core.kill().unwrap();
    core.wait().unwrap();
}
