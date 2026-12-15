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
            text: "Rispondi con una sola parola: quanto fa 2+2?".into(),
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
