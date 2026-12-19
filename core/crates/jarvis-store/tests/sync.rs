//! Two Cores of one owner, each with its own database and its own data key, converge on memory and the personalization
//! switch (ADR-049): idempotent, newest revision wins, deletions are final.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use jarvis_crypto::{Cipher, Keyring};
use jarvis_store::{NewMemory, PrincipalKind, Store, SyncApplied};
use jarvis_testkit::Cluster;
use time::{Duration, OffsetDateTime};

struct Side {
    _cl: Cluster,
    store: Store,
    owner: &'static str,
}

async fn side(owner: &'static str) -> Side {
    let cl = Cluster::start();
    let ring = Keyring::generate(1).unwrap();
    let store = Store::connect(&cl.config(), 4)
        .unwrap()
        .with_cipher(Arc::new(Cipher::new(ring)));
    store.migrate().await.unwrap();
    store
        .register_principal(owner, PrincipalKind::OwnerDevice, OffsetDateTime::now_utc())
        .await
        .unwrap();
    Side {
        _cl: cl,
        store,
        owner,
    }
}

fn new<'a>(owner: &'a str, content: &'a str) -> NewMemory<'a> {
    NewMemory {
        principal: owner,
        mtype: "user",
        scope: "global",
        classification: "internal",
        content,
        source_kind: "owner_stated",
        source_ref: "chat:turn-1",
        confirmed: true,
        confidence: None,
        retention_days: None,
        valid_until: None,
    }
}

/// One full exchange in both directions, as the two Cores do over mTLS.
async fn exchange(a: &Side, b: &Side, now: OffsetDateTime) -> (SyncApplied, SyncApplied) {
    let from_a = a.store.sync_snapshot(a.owner).await.unwrap();
    let from_b = b.store.sync_snapshot(b.owner).await.unwrap();
    let into_b = b.store.sync_apply(b.owner, &from_a, now).await.unwrap();
    let into_a = a.store.sync_apply(a.owner, &from_b, now).await.unwrap();
    (into_a, into_b)
}

async fn contents(s: &Side) -> Vec<String> {
    let mut v: Vec<String> = s
        .store
        .export_memories(s.owner)
        .await
        .unwrap()
        .into_iter()
        .map(|(m, _)| m.content)
        .collect();
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn two_cores_converge_and_a_deleted_memory_never_comes_back() {
    let a = side("owner-a").await;
    let b = side("owner-b").await;
    let t0 = OffsetDateTime::now_utc();

    let tea = a
        .store
        .remember(&new(a.owner, "prefers green tea"), t0)
        .await
        .unwrap()
        .memory_id;
    a.store
        .set_memory_attribute(a.owner, tea, "drink")
        .await
        .unwrap();
    b.store
        .remember(&new(b.owner, "works at night"), t0)
        .await
        .unwrap();

    // Each side learns the other's memory; the content is re-sealed under the receiver's own key and owner.
    let (into_a, into_b) = exchange(&a, &b, t0).await;
    assert_eq!((into_a.imported, into_b.imported), (1, 1));
    assert_eq!(contents(&a).await, contents(&b).await);
    assert_eq!(contents(&b).await.len(), 2);
    let on_b = b.store.export_memories(b.owner).await.unwrap();
    assert!(on_b.iter().all(|(m, _)| m.principal == "owner-b"));
    let snap_b = b.store.sync_snapshot(b.owner).await.unwrap();
    assert!(
        snap_b
            .memories
            .iter()
            .any(|m| m.row.memory_id == tea && m.attr_key.as_deref() == Some("drink"))
    );

    // Idempotent: repeating the exchange changes nothing.
    let (again_a, again_b) = exchange(&a, &b, t0).await;
    assert_eq!(again_a, SyncApplied::default());
    assert_eq!(again_b, SyncApplied::default());

    // The newest revision wins, and an old snapshot never rolls it back.
    let stale = a.store.sync_snapshot(a.owner).await.unwrap();
    let t1 = t0 + Duration::seconds(30);
    a.store
        .correct_memory(a.owner, tea, "prefers black tea", "changed mind", t1)
        .await
        .unwrap()
        .unwrap();
    let (_, into_b) = exchange(&a, &b, t1).await;
    assert_eq!(into_b.updated, 1);
    assert!(contents(&b).await.contains(&"prefers black tea".to_owned()));
    let rolled_back = a.store.sync_apply(a.owner, &stale, t1).await.unwrap();
    assert_eq!(rolled_back, SyncApplied::default());
    assert!(contents(&a).await.contains(&"prefers black tea".to_owned()));

    // A deletion on one side deletes on both; a stale copy cannot bring it back.
    let night_snapshot = b.store.sync_snapshot(b.owner).await.unwrap();
    let night = night_snapshot
        .memories
        .iter()
        .find(|m| m.row.content == "works at night")
        .unwrap()
        .row
        .memory_id;
    assert!(
        b.store
            .forget_memory(b.owner, night, t1 + Duration::seconds(5))
            .await
            .unwrap()
    );
    let (into_a, _) = exchange(&a, &b, t1 + Duration::seconds(6)).await;
    assert_eq!(into_a.forgotten, 1);
    assert_eq!(contents(&a).await, vec!["prefers black tea".to_owned()]);
    let back = b
        .store
        .sync_apply(b.owner, &night_snapshot, t1 + Duration::seconds(7))
        .await
        .unwrap();
    assert_eq!(back.imported, 0);
    assert_eq!(contents(&b).await, vec!["prefers black tea".to_owned()]);

    // The personalization switch follows whoever changed it last.
    a.store
        .set_personalization(a.owner, false, t1 + Duration::seconds(10))
        .await
        .unwrap();
    let (_, into_b) = exchange(&a, &b, t1 + Duration::seconds(11)).await;
    assert!(into_b.personalization_changed);
    let sb = b.store.sync_snapshot(b.owner).await.unwrap();
    assert_eq!(sb.personalization.map(|p| p.0), Some(false));
}
