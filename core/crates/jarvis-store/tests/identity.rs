//! Persistent identity and the Authorizer port adapter (REQ-VIS-001, REQ-CORE-003).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use jarvis_domain::identity::{HONESTY_CLAUSE, IdentityDoc, compose_identity_block};
use jarvis_domain::{Authorizer, Decision, Effect};
use jarvis_store::{PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

#[tokio::test(flavor = "multi_thread")]
async fn identity_is_owner_approved_versioned_and_identical_for_every_provider_and_client() {
    let cl = Cluster::start();
    let s = Store::connect(&cl.config(), 4).unwrap();
    s.migrate().await.unwrap();
    s.register_principal("owner", PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    s.register_principal("agent", PrincipalKind::Agent, now())
        .await
        .unwrap();
    assert!(s.identity().await.unwrap().is_none());
    let doc = IdentityDoc {
        display_name: "Jarvis".into(),
        tone: "concise, dry humour".into(),
        preferences: vec![
            ("units".into(), "metric".into()),
            ("language".into(), "it".into()),
        ],
    };
    // An agent cannot rewrite identity; the owner can; every change bumps the revision.
    assert!(s.set_identity(&doc, "agent", now()).await.is_err());
    assert_eq!(s.set_identity(&doc, "owner", now()).await.unwrap(), 1);
    let mut v2 = doc.clone();
    v2.preferences
        .push(("timezone".into(), "Europe/Rome".into()));
    assert_eq!(s.set_identity(&v2, "owner", now()).await.unwrap(), 2);
    let bad = IdentityDoc {
        display_name: "x\u{7}".into(),
        ..doc.clone()
    };
    assert!(s.set_identity(&bad, "owner", now()).await.is_err());

    // Two clients read it; the block composed for two different providers is byte-identical.
    let (a, ra) = s.identity().await.unwrap().unwrap();
    let (b, _) = s.identity().await.unwrap().unwrap();
    assert_eq!(ra, 2);
    let for_nim = compose_identity_block(&a);
    let for_local = compose_identity_block(&b);
    assert_eq!(for_nim, for_local);
    assert!(
        for_nim.contains("Preference timezone: Europe/Rome") && for_nim.contains(HONESTY_CLAUSE)
    );
    assert!(s.verify_audit(None).await.unwrap().records >= 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_store_implements_the_authorizer_port() {
    async fn ask(a: &dyn Authorizer, who: &str) -> Decision {
        a.authorize(who, "chat").await.unwrap()
    }
    let cl = Cluster::start();
    let s = Store::connect(&cl.config(), 4).unwrap();
    s.migrate().await.unwrap();
    s.register_principal("p", PrincipalKind::OwnerDevice, now())
        .await
        .unwrap();
    assert_eq!(ask(&s, "p").await, Decision::DenyDefault);
    s.add_rule("p", "chat", Effect::Allow, now()).await.unwrap();
    assert_eq!(ask(&s, "p").await, Decision::Allow);
    cl.stop();
    assert!(
        Authorizer::authorize(&s, "p", "chat").await.is_err(),
        "storage failure surfaces as an error (callers deny)"
    );
}
