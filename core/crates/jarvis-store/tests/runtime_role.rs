//! The running Core is not the schema owner (REQ-DAT-001, AT-DAT-001) against a real PostgreSQL.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use jarvis_domain::Effect;
use jarvis_store::{PrincipalKind, Store};
use jarvis_testkit::Cluster;
use time::OffsetDateTime;
use tokio_postgres::NoTls;

#[tokio::test(flavor = "multi_thread")]
async fn the_runtime_role_works_but_cannot_change_the_schema_or_rewrite_history() {
    let cl = Cluster::start();
    // First start: the role does not exist yet, migrations run through the owner connection, then work runs as the role.
    let s = Store::connect_runtime(&cl.config(), 4).unwrap();
    s.migrate().await.unwrap();
    let now = OffsetDateTime::now_utc();
    s.register_principal("p1", PrincipalKind::Service, now)
        .await
        .unwrap();
    s.add_rule("p1", "x.read", Effect::Allow, now)
        .await
        .unwrap();
    let id = s
        .create_conversation("p1", "t", "internal", now)
        .await
        .unwrap();
    s.append_user_turn(id, "c1", "ciao", now).await.unwrap();
    s.ping().await.unwrap();
    // The same grants, seen on a raw session that assumes the role.
    let (client, conn) = cl.config().connect(NoTls).await.unwrap();
    tokio::spawn(conn);
    client
        .batch_execute("set role jarvis_core_runtime")
        .await
        .unwrap();
    let who: String = client
        .query_one("select current_user", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(who, "jarvis_core_runtime");
    for (what, sql) in [
        ("create a table", "create table core.evil (x int)"),
        ("drop a table", "drop table core.turn"),
        ("alter a table", "alter table core.turn add column y int"),
        ("delete a turn", "delete from core.turn"),
        ("rewrite a turn", "update core.turn set role = 'user'"),
        ("delete audit", "delete from security.audit_log"),
        ("rewrite audit", "update security.audit_log set actor = 'x'"),
        ("truncate", "truncate core.conversation"),
    ] {
        let e = client.batch_execute(sql).await.expect_err(what);
        let code = e
            .code()
            .map(tokio_postgres::error::SqlState::code)
            .unwrap_or_default();
        assert!(
            code == "42501" || code == "42P01",
            "{what}: expected a privilege error, got {e}"
        );
    }
}
