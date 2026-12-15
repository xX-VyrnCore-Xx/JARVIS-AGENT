//! LIVE call to NVIDIA NIM through the real gateway (REQ-INF-001). Ignored by default: it needs a
//! key and the network. Run with
//! `JARVIS_NIM_KEY_FILE=~/.jarvis/secrets/nim.key JARVIS_NIM_MODEL=<id> cargo test -p jarvis-core --test live_nim -- --ignored --nocapture`.
//! The key is read from a 0600 file outside the repository and is never printed.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use jarvis_core::Daemon;
use jarvis_core::egress::{Gateway, LoopbackTcp};
use jarvis_core::http::Endpoint;
use jarvis_core::inference::{Binding, InferRequest, InferenceGateway, Message, Outcome};
use jarvis_domain::identity::IdentityDoc;
use jarvis_domain::inference::{Complexity, ModelProfile, Provider, Registry};
use jarvis_domain::{Clock, DataClass};
use jarvis_store::{PrincipalKind, Store, notice_digest};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;

struct Real;
impl Clock for Real {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

const NOTICE: &str =
    "NVIDIA NIM may retain prompts per its terms; copies already sent cannot be recalled.";

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live network call; needs JARVIS_NIM_KEY_FILE"]
async fn a_real_nim_request_streams_through_the_gateway_and_is_accounted() {
    let key_file = std::env::var("JARVIS_NIM_KEY_FILE").expect("JARVIS_NIM_KEY_FILE");
    let model_id = std::env::var("JARVIS_NIM_MODEL")
        .unwrap_or_else(|_| "nvidia/nemotron-3.5-lightning-30b-a3b".into());
    let key = std::fs::read_to_string(key_file).unwrap().trim().to_owned();

    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 8).unwrap();
    let daemon = Daemon::new(store.clone(), Arc::new(Real), None);
    daemon.start().await.unwrap();
    let now = OffsetDateTime::now_utc();
    store
        .register_principal("owner", PrincipalKind::OwnerDevice, now)
        .await
        .unwrap();
    let host = "integrate.api.nvidia.com";
    let cid = store
        .register_connector(host, 443, &["inference"], DataClass::Internal, NOTICE, now)
        .await
        .unwrap();
    store
        .enable_connector(cid, notice_digest(NOTICE), "owner", now)
        .await
        .unwrap();
    let registry = Registry {
        version: 1,
        models: vec![ModelProfile {
            provider: Provider::Nim,
            model_id: model_id.clone(),
            context_tokens: 128_000,
            supports_schema: false,
            max_class: DataClass::Internal,
            quality: 70,
            latency_ms: 0,
            verified_free: true,
            available: true,
        }],
    };
    let bindings = vec![Binding {
        model_id: model_id.clone(),
        endpoint: Endpoint {
            host: host.into(),
            port: 443,
            path: "/v1/chat/completions".into(),
            tls: true,
            api_key: Some(key),
        },
    }];
    let identity = IdentityDoc {
        display_name: "Jarvis".into(),
        tone: "concise".into(),
        preferences: vec![],
    };
    let egress = Arc::new(Gateway::new(daemon.clone(), Arc::new(LoopbackTcp)));
    let gw = InferenceGateway::new(daemon, egress, registry, bindings, Some(identity));
    let started = Instant::now();
    let a = gw
        .infer(&InferRequest {
            request_id: "live-1".into(),
            messages: vec![Message {
                role: "user",
                content: "Reply with exactly one word: pong".into(),
            }],
            label: Some(DataClass::Internal),
            purpose: "inference".into(),
            max_output_tokens: Some(256),
            complexity: Complexity::Complex,
            needs_schema: false,
            deadline: Duration::from_secs(60),
            agent_id: Some("owner".into()),
            priority: jarvis_domain::queue::Priority::Normal,
        })
        .await
        .map_err(|u| format!("{u:?}"))
        .unwrap();
    println!(
        "LIVE provider={:?} model={} latency_ms={} tokens={:?} reasons={:?}",
        a.provider,
        a.model_id,
        started.elapsed().as_millis(),
        a.tokens,
        a.reasons
    );
    match &a.outcome {
        Outcome::Complete { text } => {
            println!("LIVE answer_len={}", text.len());
            assert!(text.to_lowercase().contains("pong"), "unexpected answer");
        }
        Outcome::Incomplete { why, .. } => panic!("incomplete: {why:?}"),
    }
}
