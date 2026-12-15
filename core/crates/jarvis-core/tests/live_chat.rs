#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Live check against a running dev Core (`JARVIS_DEV_NIM=1 scripts/dev_core.sh start`): the owner
//! principal asks a real question through the real gateway and the overview reflects it.
//! `JARVIS_CORE_SOCKET=... cargo test -p jarvis-core --test live_chat -- --ignored --nocapture`

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    AskRequest, CreateConversationRequest, OverviewRequest,
    conversation_service_client::ConversationServiceClient,
    system_service_client::SystemServiceClient,
};
use tokio::net::UnixStream;
use tonic::transport::Endpoint;
use tower::service_fn;

#[tokio::test]
#[ignore = "needs a running dev Core with a NIM binding"]
async fn owner_chat_goes_through_the_real_gateway() {
    let sock = std::env::var("JARVIS_CORE_SOCKET").expect("JARVIS_CORE_SOCKET");
    let ch = Endpoint::try_from("http://[::]:50051")
        .unwrap()
        .connect_with_connector(service_fn(move |_| {
            let p = sock.clone();
            async move { Ok::<_, std::io::Error>(TokioIo::new(UnixStream::connect(p).await?)) }
        }))
        .await
        .unwrap();
    let mut sys = SystemServiceClient::new(ch.clone());
    let mut chat = ConversationServiceClient::new(ch);
    let before = sys.overview(OverviewRequest {}).await.unwrap().into_inner();
    let inf = before.inference.clone().unwrap();
    assert!(
        inf.configured && inf.connector_enabled,
        "dev Core must run with JARVIS_DEV_NIM=1"
    );
    let conv = chat
        .create(CreateConversationRequest {
            principal_id: "local-owner".into(),
            title: "live".into(),
            classification: "internal".into(),
        })
        .await
        .unwrap()
        .into_inner()
        .conversation_id;
    let r = chat
        .ask(AskRequest {
            principal_id: "local-owner".into(),
            conversation_id: conv,
            client_turn_id: uuid::Uuid::new_v4().to_string(),
            text: "Rispondi con una sola parola: qual è la capitale della Francia?".into(),
        })
        .await
        .unwrap()
        .into_inner();
    let a = r.assistant_turn.unwrap();
    println!(
        "path={} status={} provider={} model={} text={:?}",
        a.path, a.status, a.provider, a.model_id, a.content
    );
    assert_eq!(a.path, "model");
    assert_eq!(a.status, "final");
    let after = sys
        .overview(OverviewRequest {})
        .await
        .unwrap()
        .into_inner()
        .inference
        .unwrap();
    assert_eq!(after.requests_total, inf.requests_total + 1);
    assert_eq!(after.in_flight, 0);
}

#[tokio::test]
#[ignore = "needs a running dev Core with a NIM binding"]
async fn a_remembered_fact_reaches_the_real_model_as_context() {
    let sock = std::env::var("JARVIS_CORE_SOCKET").expect("JARVIS_CORE_SOCKET");
    let ch = Endpoint::try_from("http://[::]:50051")
        .unwrap()
        .connect_with_connector(service_fn(move |_| {
            let p = sock.clone();
            async move { Ok::<_, std::io::Error>(TokioIo::new(UnixStream::connect(p).await?)) }
        }))
        .await
        .unwrap();
    let mut chat = ConversationServiceClient::new(ch);
    let conv = chat
        .create(CreateConversationRequest {
            principal_id: "local-owner".into(),
            title: "live-memory".into(),
            classification: "internal".into(),
        })
        .await
        .unwrap()
        .into_inner()
        .conversation_id;
    let say = |text: &str| {
        let mut c = chat.clone();
        let (conv, text) = (conv.clone(), text.to_owned());
        async move {
            c.ask(AskRequest {
                principal_id: "local-owner".into(),
                conversation_id: conv,
                client_turn_id: uuid::Uuid::new_v4().to_string(),
                text,
            })
            .await
            .unwrap()
            .into_inner()
            .assistant_turn
            .unwrap()
        }
    };
    let stored = say("Ricorda che il mio gatto si chiama Zefiro").await;
    println!("remember: {:?}", stored.content);
    let a = say("Come si chiama il mio gatto? Rispondi con una parola.").await;
    println!("path={} status={} text={:?}", a.path, a.status, a.content);
    assert_eq!(a.path, "model");
    assert!(
        a.content.to_lowercase().contains("zefiro"),
        "the model must have seen the fact: {}",
        a.content
    );
}
