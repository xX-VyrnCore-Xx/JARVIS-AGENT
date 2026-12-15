//! Referential and idempotency constraints against a real PostgreSQL (REQ-DAT-002): the database
//! itself refuses orphans and duplicates, whatever the application code does.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use jarvis_domain::Scope;
use jarvis_domain::autonomy::GoalDraft;
use jarvis_store::{PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
use tokio_postgres::{Client, NoTls};
use uuid::Uuid;

async fn sqlstate(
    c: &Client,
    sql: &str,
    params: &[&(dyn tokio_postgres::types::ToSql + Sync)],
) -> String {
    let e = c
        .execute(sql, params)
        .await
        .expect_err("the database must refuse this");
    e.code().map(|s| s.code().to_owned()).unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_database_refuses_orphans_and_duplicates() {
    let cl = Cluster::start();
    let s = Store::connect(&cl.config(), 4).unwrap();
    s.migrate().await.unwrap();
    let now = OffsetDateTime::now_utc();
    s.register_principal("owner", PrincipalKind::OwnerDevice, now)
        .await
        .unwrap();
    let goal = s
        .create_goal(
            "owner",
            &GoalDraft {
                description: "g".into(),
                criteria: vec![("k".into(), "t".into())],
                scope: Scope::new(["fs.read"], "n"),
                budget_runs: 1,
            },
            3,
            None,
            None,
            now,
        )
        .await
        .unwrap();
    let (c, conn) = cl.config().connect(NoTls).await.unwrap();
    tokio::spawn(conn);
    let ghost = Uuid::new_v4();
    const FK: &str = "23503";
    const UNIQUE: &str = "23505";

    // Orphans: a child row whose parent does not exist.
    assert_eq!(
        sqlstate(&c, "insert into core.turn (conversation_id, seq, turn_id, role, content, client_turn_id, status, path, created_at) values ($1, 1, $2, 'user', '\\x00', 'c1', 'final', 'none', now())", &[&ghost, &Uuid::new_v4()]).await,
        FK
    );
    assert_eq!(sqlstate(&c, "insert into core.memory_revision (memory_id, revision, content, reason, at) values ($1, 1, '\\x00', 'r', now())", &[&ghost]).await, FK);
    assert_eq!(
        sqlstate(
            &c,
            "insert into core.goal_criterion (goal_id, key, text) values ($1, 'k', 't')",
            &[&ghost]
        )
        .await,
        FK
    );
    assert_eq!(sqlstate(&c, "insert into core.goal (goal_id, owner_id, description, scope_actions, scope_prefix, budget_runs, state, created_at, updated_at) values ($1, 'nobody', 'd', '{}', '', 1, 'DRAFT', now(), now())", &[&ghost]).await, FK);
    // A parent with children cannot be removed from under them.
    assert_eq!(
        sqlstate(&c, "delete from core.goal where goal_id = $1", &[&goal]).await,
        FK
    );
    assert_eq!(
        sqlstate(
            &c,
            "delete from security.principal where principal_id = 'owner'",
            &[]
        )
        .await,
        FK
    );

    // Duplicates: the same idempotency key twice.
    let conv = Uuid::new_v4();
    c.execute("insert into core.conversation (conversation_id, owner, title, created_at) values ($1, 'owner', 't', now())", &[&conv]).await.unwrap();
    let turn = Uuid::new_v4();
    let ins = "insert into core.turn (conversation_id, seq, turn_id, role, content, client_turn_id, status, path, created_at) values ($1, $2, $3, 'user', '\\x00', $4, 'final', 'none', now())";
    c.execute(ins, &[&conv, &1_i64, &turn, &"c1"])
        .await
        .unwrap();
    assert_eq!(
        sqlstate(&c, ins, &[&conv, &2_i64, &turn, &"c2"]).await,
        UNIQUE,
        "same turn id"
    );
    assert_eq!(
        sqlstate(&c, ins, &[&conv, &1_i64, &Uuid::new_v4(), &"c3"]).await,
        UNIQUE,
        "same sequence slot"
    );
    let again = s
        .create_goal(
            "owner",
            &GoalDraft {
                description: "g2".into(),
                criteria: vec![("k".into(), "t".into())],
                scope: Scope::new(["fs.read"], "n"),
                budget_runs: 1,
            },
            3,
            None,
            None,
            now,
        )
        .await
        .unwrap();
    assert_eq!(
        sqlstate(
            &c,
            "insert into core.goal_criterion (goal_id, key, text) values ($1, 'k', 'again')",
            &[&again]
        )
        .await,
        UNIQUE,
        "criterion key twice"
    );
    assert_eq!(sqlstate(&c, "insert into core.trigger_fire (dedup_key, trigger_id, fired_at, run_id) values ('x', $1, now(), $2)", &[&ghost, &ghost]).await, FK);
}
