//! `jarvis-core` daemon entry point.
//!
//! Usage: `jarvis-core --socket <path> --pg-socket-dir <dir> [--pg-user jarvis] [--pg-db postgres]
//! [--lease-ttl-secs 30]`
//! No credentials are accepted on the command line; the database is reached over a Unix socket.

use std::path::PathBuf;
use std::sync::Arc;

use jarvis_core::Daemon;
use jarvis_domain::SystemClock;
use jarvis_store::Store;
use tokio::signal::unix::{SignalKind, signal};
use tracing::error;

struct Args {
    socket: PathBuf,
    pg_dir: PathBuf,
    pg_user: String,
    pg_db: String,
    lease_ttl_secs: i64,
}

fn parse() -> Result<Args, String> {
    let (mut socket, mut pg_dir, mut pg_user, mut pg_db) =
        (None, None, "jarvis".to_owned(), "postgres".to_owned());
    let mut lease_ttl_secs = 30i64;
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--socket" => socket = Some(PathBuf::from(val()?)),
            "--pg-socket-dir" => pg_dir = Some(PathBuf::from(val()?)),
            "--pg-user" => pg_user = val()?,
            "--pg-db" => pg_db = val()?,
            "--lease-ttl-secs" => {
                lease_ttl_secs = val()?
                    .parse()
                    .map_err(|_| "--lease-ttl-secs must be an integer")?;
                if !(2..=3600).contains(&lease_ttl_secs) {
                    return Err("--lease-ttl-secs must be within 2..=3600".into());
                }
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(Args {
        socket: socket.ok_or("--socket is required")?,
        pg_dir: pg_dir.ok_or("--pg-socket-dir is required")?,
        pg_user,
        pg_db,
        lease_ttl_secs,
    })
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    tracing_subscriber::fmt().with_target(false).init();
    let args = match parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            return std::process::ExitCode::from(2);
        }
    };
    let mut cfg = tokio_postgres::Config::new();
    cfg.host_path(&args.pg_dir)
        .user(&args.pg_user)
        .dbname(&args.pg_db);
    let run = async {
        let store = Store::connect(&cfg, 16)?;
        let ttl = time::Duration::seconds(args.lease_ttl_secs);
        let daemon = Daemon::with_lease_ttl(store, Arc::new(SystemClock), None, ttl);
        // After a crash the previous instance's lease must expire first: wait for it, bounded.
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_secs(u64::try_from(args.lease_ttl_secs).unwrap_or(30) + 10);
        loop {
            match daemon.start().await {
                Ok(()) => break,
                Err(jarvis_core::ServeError::Store(jarvis_store::StoreError::Rejected(d)))
                    if d.code == "runtime.lease_held" && std::time::Instant::now() < deadline =>
                {
                    tracing::warn!("another Core holds the lease; waiting for it to expire");
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
                Err(e) => return Err(e.into()),
            }
        }
        let mut term = signal(SignalKind::terminate())?;
        let stop = async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
        };
        daemon.serve(&args.socket, stop).await?;
        Ok::<(), Box<dyn std::error::Error>>(())
    };
    match run.await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            error!(error = %e, "core terminated with an error");
            std::process::ExitCode::FAILURE
        }
    }
}
