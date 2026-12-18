//! Hybrid memory search through the real `jarvis-core` binary with the real local embedding model (ADR-037/039).
//! Needs the weights: `JARVIS_EMBED_DIR=<dir with config.json, tokenizer.json, model.safetensors>`; without them the
//! test prints NOT run and passes vacuously, so it can never be mistaken for evidence.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    MemorySearchRequest, ReadyRequest, RememberRequest, health_service_client::HealthServiceClient,
    memory_service_client::MemoryServiceClient,
};
use jarvis_domain::Effect;
use jarvis_store::{PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
use tokio::net::UnixStream;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

fn spawn_core(cl: &Cluster, sock: &Path, keys: &Path, ws: &Path, embed: Option<&Path>) -> Child {
    let mut c = Command::new(env!("CARGO_BIN_EXE_jarvis-core"));
    if let Some(d) = embed {
        c.arg("--embed-model-dir").arg(d);
    }
    c.arg("--socket")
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

async fn search(
    m: &mut MemoryServiceClient<Channel>,
    query: &str,
) -> jarvis_contracts::v1::MemorySearchResponse {
    m.search(q("owner", query)).await.unwrap().into_inner()
}

#[tokio::test(flavor = "multi_thread")]
async fn paraphrases_are_found_with_the_local_model_and_unrelated_queries_are_not() {
    let Some(dir) = std::env::var_os("JARVIS_EMBED_DIR").map(std::path::PathBuf::from) else {
        eprintln!("NOT run: set JARVIS_EMBED_DIR to the e5 weights directory");
        return;
    };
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
    store
        .register_principal("owner", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    for a in ["memory.write", "memory.read"] {
        store.add_rule("owner", a, Effect::Allow, t).await.unwrap();
    }
    let facts = [
        "Sono allergico alle arachidi e devo evitare qualsiasi cibo che le contenga.",
        "La password del wifi di casa è cambiata il mese scorso; il router è nello studio.",
        "Vado in palestra il martedì e il giovedì sera, dopo le diciotto.",
    ];
    // Without the model: a paraphrase shares no content word, so the lexical search finds nothing.
    let mut core = spawn_core(&cl, &sock, &keys, &ws, None);
    let mut m = MemoryServiceClient::new(connect(&sock).await);
    for f in facts {
        m.remember(rem("owner", "user", "global", "internal", f))
            .await
            .unwrap();
    }
    let lexical = search(&mut m, "cosa mi fa stare male se lo mangio").await;
    assert!(
        lexical.no_result,
        "lexical search must not find a paraphrase"
    );
    assert!(lexical.semantic_index.starts_with("unavailable"));
    core.kill().unwrap();
    core.wait().unwrap();
    let _ = std::fs::remove_file(&sock);

    // With the model: the paraphrase finds the allergy memory first, an unrelated question finds nothing.
    let mut core = spawn_core(&cl, &sock, &keys, &ws, Some(&dir));
    let mut m = MemoryServiceClient::new(connect(&sock).await);
    let hit = search(&mut m, "cosa mi fa stare male se lo mangio").await;
    assert!(
        !hit.no_result && hit.hits[0].excerpt.contains("arachidi"),
        "{:?}",
        hit.hits
    );
    assert!(hit.semantic_index.contains("e5"));
    let gym = search(&mut m, "quando devo allenarmi").await;
    assert!(gym.hits[0].excerpt.contains("palestra"), "{:?}", gym.hits);
    let none = search(&mut m, "qual è la capitale dell'Australia").await;
    assert!(
        none.no_result,
        "an unrelated question must not return a memory: {:?}",
        none.hits
    );
    core.kill().unwrap();
    core.wait().unwrap();
}
