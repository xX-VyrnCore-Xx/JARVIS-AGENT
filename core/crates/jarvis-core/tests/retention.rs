//! Retention (REQ-LIFE-003): expired memories leave the table and their history.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use jarvis_store::{NewMemory, PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::{Duration, OffsetDateTime};

fn mem<'a>(text: &'a str, days: Option<u32>) -> NewMemory<'a> {
    NewMemory {
        principal: "owner",
        mtype: "working",
        scope: "global",
        classification: "internal",
        content: text,
        source_kind: "owner_stated",
        source_ref: "-",
        confirmed: true,
        confidence: None,
        retention_days: days,
        valid_until: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn expired_memories_are_removed_with_their_history_and_the_rest_stay() {
    let cl = Cluster::start();
    let store = Store::connect(&cl.config(), 4).unwrap();
    store.migrate().await.unwrap();
    let t = OffsetDateTime::now_utc();
    store
        .register_principal("owner", PrincipalKind::OwnerDevice, t)
        .await
        .unwrap();
    let short = store
        .remember(&mem("working note, expires soon", Some(1)), t)
        .await
        .unwrap();
    let long = store
        .remember(&mem("working note, kept a month", Some(30)), t)
        .await
        .unwrap();
    let forever = store
        .remember(&mem("a standing fact without retention", None), t)
        .await
        .unwrap();

    assert_eq!(
        store
            .purge_expired_memories(t + Duration::hours(12))
            .await
            .unwrap(),
        0,
        "nothing is due yet"
    );
    assert_eq!(
        store
            .purge_expired_memories(t + Duration::days(2))
            .await
            .unwrap(),
        1
    );
    let left: Vec<_> = store
        .export_memories("owner")
        .await
        .unwrap()
        .into_iter()
        .map(|(r, _)| r.memory_id)
        .collect();
    assert!(
        !left.contains(&short.memory_id)
            && left.contains(&long.memory_id)
            && left.contains(&forever.memory_id)
    );

    let (db, conn) = cl.config().connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let revisions: i64 = db
        .query_one(
            "select count(*) from core.memory_revision where memory_id = $1",
            &[&short.memory_id],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(
        revisions, 0,
        "no revision text of an expired memory survives"
    );
    assert_eq!(
        store
            .purge_expired_memories(t + Duration::days(40))
            .await
            .unwrap(),
        1,
        "the month-long one expires on its own date"
    );
}
