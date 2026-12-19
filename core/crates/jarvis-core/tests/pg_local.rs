//! The private loopback cluster (ADR-049): SCRAM password, loopback only, idempotent start, clean stop.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use jarvis_core::pg_local::{ensure_running, stop};

/// Same discovery as the test kit: `JARVIS_PG_BIN`, else Homebrew `postgresql@17`, else Debian/Ubuntu paths.
fn bin() -> PathBuf {
    if let Ok(p) = std::env::var("JARVIS_PG_BIN") {
        return PathBuf::from(p);
    }
    for c in [
        "/opt/homebrew/opt/postgresql@17/bin",
        "/usr/local/opt/postgresql@17/bin",
        "/usr/lib/postgresql/17/bin",
        "/usr/lib/postgresql/16/bin",
    ] {
        if std::path::Path::new(c).join("initdb").exists() {
            return PathBuf::from(c);
        }
    }
    panic!("PostgreSQL binaries not found: install postgresql@17 or set JARVIS_PG_BIN");
}

async fn connect(
    port: u16,
    password: &str,
) -> Result<tokio_postgres::Client, tokio_postgres::Error> {
    let mut c = tokio_postgres::Config::new();
    c.host("127.0.0.1")
        .port(port)
        .user("jarvis")
        .password(password)
        .dbname("postgres");
    let (client, conn) = c.connect(tokio_postgres::NoTls).await?;
    tokio::spawn(conn);
    Ok(client)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_private_cluster_needs_its_password_and_listens_on_loopback_only() {
    let dir = tempfile::tempdir().unwrap();
    let (data, state) = (dir.path().join("data"), dir.path().join("state"));
    let pg = ensure_running(&bin(), &data, &state).unwrap();
    let password = std::fs::read_to_string(&pg.password_file).unwrap();
    let password = password.trim();
    assert_eq!(password.len(), 64);

    let ok = connect(pg.port, password).await.unwrap();
    assert_eq!(
        ok.query_one("select 1", &[])
            .await
            .unwrap()
            .get::<_, i32>(0),
        1
    );
    assert!(connect(pg.port, "wrong").await.is_err());
    let hba = std::fs::read_to_string(data.join("pg_hba.conf")).unwrap();
    assert!(
        !hba.lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .any(|l| l.contains("trust")),
        "trust authentication must never be configured"
    );
    let listen = ok
        .query_one("show listen_addresses", &[])
        .await
        .unwrap()
        .get::<_, String>(0);
    assert_eq!(listen, "127.0.0.1");

    // Idempotent: a second call finds it running, on the same port, with the same password.
    let again = ensure_running(&bin(), &data, &state).unwrap();
    assert_eq!(again, pg);

    stop(&bin(), &data).unwrap();
    assert!(connect(pg.port, password).await.is_err());
    // Starting again reuses the data, the port and the password.
    let back = ensure_running(&bin(), &data, &state).unwrap();
    assert_eq!(back.port, pg.port);
    assert!(connect(back.port, password).await.is_ok());
    stop(&bin(), &data).unwrap();

    // Losing the password file while data exists is refused instead of silently re-initialising.
    std::fs::remove_file(&pg.password_file).unwrap();
    assert!(ensure_running(&bin(), &data, &state).is_err());
}
