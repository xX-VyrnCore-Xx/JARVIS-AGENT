//! Interrupted speech (REQ-CNV-004): the Core records how much of a reply was heard, keeps committed
//! outcomes whole, never repeats an external operation and never treats unheard text as delivered.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    AskRequest, CreateConversationRequest, ListRunsRequest, ListTurnsRequest, MarkDeliveredRequest,
    ReadyRequest, conversation_service_client::ConversationServiceClient,
    health_service_client::HealthServiceClient, tool_service_client::ToolServiceClient,
};
use jarvis_domain::Effect;
use jarvis_store::{PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
use tokio::net::UnixStream;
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

fn ask(p: &str, conv: &str, id: &str, text: &str) -> AskRequest {
    AskRequest {
        principal_id: p.into(),
        conversation_id: conv.into(),
        client_turn_id: id.into(),
        text: text.into(),
    }
}

async fn new_conv(chat: &mut ConversationServiceClient<Channel>, p: &str) -> String {
    chat.create(CreateConversationRequest {
        principal_id: p.into(),
        title: "t".into(),
        classification: String::new(),
    })
    .await
    .unwrap()
    .into_inner()
    .conversation_id
}

fn mark(p: &str, conv: &str, seq: u64, n: u32) -> MarkDeliveredRequest {
    MarkDeliveredRequest {
        principal_id: p.into(),
        conversation_id: conv.into(),
        seq,
        delivered_chars: n,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_reply_keeps_its_boundary_and_repeats_nothing() {
    let cl = Cluster::start();
    let sock = cl.dir().join("core.sock");
    let keys = cl.dir().join("keys");
    let ws = cl.dir().join("ws");
    std::fs::create_dir_all(ws.join("notes")).unwrap();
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
    for p in ["owner", "other"] {
        store
            .register_principal(p, PrincipalKind::OwnerDevice, t)
            .await
            .unwrap();
        for a in [
            "conversation.create",
            "conversation.ask",
            "conversation.read",
            "conversation.deliver",
        ] {
            store.add_rule(p, a, Effect::Allow, t).await.unwrap();
        }
    }
    for a in [
        "tool.fs.list",
        "tool.fs.read",
        "tool.fs.write",
        "tool.runs.read",
    ] {
        store.add_rule("owner", a, Effect::Allow, t).await.unwrap();
    }
    store
        .register_principal("mute", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    for a in [
        "conversation.create",
        "conversation.ask",
        "conversation.read",
    ] {
        store.add_rule("mute", a, Effect::Allow, t).await.unwrap();
    }
    let mut core = spawn_core(&cl, &sock, &keys, &ws);
    let ch = connect(&sock).await;
    let (mut chat, mut tools) = (
        ConversationServiceClient::new(ch.clone()),
        ToolServiceClient::new(ch),
    );
    let conv = new_conv(&mut chat, "owner").await;

    // A reply that proposes a write (an external effect waiting for approval).
    let first = chat
        .ask(ask(
            "owner",
            &conv,
            "w1",
            "Crea il file notes/new.txt con testo: ciao",
        ))
        .await
        .unwrap()
        .into_inner();
    let (user, reply) = (first.user_turn.unwrap(), first.assistant_turn.unwrap());
    assert!(!reply.run_id.is_empty() && !reply.interrupted, "{reply:?}");
    let total = u32::try_from(reply.content.chars().count()).unwrap();
    let runs = |tools: &mut ToolServiceClient<Channel>| {
        let mut tools = tools.clone();
        async move {
            tools
                .list_runs(ListRunsRequest {
                    principal_id: "owner".into(),
                    limit: 50,
                })
                .await
                .unwrap()
                .into_inner()
                .runs
                .len()
        }
    };
    let runs_before = runs(&mut tools).await;

    // The owner interrupted after 10 characters.
    let m = chat
        .mark_delivered(mark("owner", &conv, reply.seq, 10))
        .await
        .unwrap()
        .into_inner();
    assert_eq!((m.delivered_chars, m.total_chars), (10, total));
    // A later, larger report cannot claim more was heard; a smaller one lowers the boundary.
    let m = chat
        .mark_delivered(mark("owner", &conv, reply.seq, 400))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        m.delivered_chars, 10,
        "nothing more is heard after the audio stopped"
    );

    // Refusals: a user turn, an unknown turn, someone else's conversation, a principal without the right.
    for seq in [user.seq, 99] {
        assert_eq!(
            chat.mark_delivered(mark("owner", &conv, seq, 1))
                .await
                .unwrap_err()
                .code(),
            tonic::Code::InvalidArgument
        );
    }
    assert_eq!(
        chat.mark_delivered(mark("other", &conv, reply.seq, 1))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::PermissionDenied
    );
    assert_eq!(
        chat.mark_delivered(mark("mute", &conv, reply.seq, 1))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::PermissionDenied
    );

    // The reply stays whole and committed; the boundary is reported next to it.
    let listed = chat
        .list(ListTurnsRequest {
            principal_id: "owner".into(),
            conversation_id: conv.clone(),
            after_seq: 0,
            limit: 10,
        })
        .await
        .unwrap()
        .into_inner()
        .turns;
    let a = listed.iter().find(|t| t.seq == reply.seq).unwrap();
    assert_eq!(
        a.content, reply.content,
        "the committed reply is never rewritten"
    );
    assert!(a.interrupted && a.delivered_chars == 10);
    assert!(
        !listed
            .iter()
            .find(|t| t.seq == user.seq)
            .unwrap()
            .interrupted
    );

    // Resuming (the client retries the same turn) repeats no external operation.
    let again = chat
        .ask(ask(
            "owner",
            &conv,
            "w1",
            "Crea il file notes/new.txt con testo: ciao",
        ))
        .await
        .unwrap()
        .into_inner();
    assert!(again.duplicate);
    let r2 = again.assistant_turn.unwrap();
    assert_eq!(
        (r2.run_id.as_str(), r2.interrupted),
        (reply.run_id.as_str(), true)
    );
    assert_eq!(
        runs(&mut tools).await,
        runs_before,
        "no second run was created"
    );
    assert!(!ws.join("notes/new.txt").exists());

    core.kill().unwrap();
    core.wait().unwrap();
}
