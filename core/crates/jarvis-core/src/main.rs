//! `jarvis-core` daemon entry point.
//!
//! Usage: `jarvis-core --socket <path> --pg-socket-dir <dir> [--pg-user jarvis] [--pg-db postgres]`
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
}

fn parse() -> Result<Args, String> {
    let (mut socket, mut pg_dir, mut pg_user, mut pg_db) =
        (None, None, "jarvis".to_owned(), "postgres".to_owned());
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--socket" => socket = Some(PathBuf::from(val()?)),
            "--pg-socket-dir" => pg_dir = Some(PathBuf::from(val()?)),
            "--pg-user" => pg_user = val()?,
            "--pg-db" => pg_db = val()?,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(Args {
        socket: socket.ok_or("--socket is required")?,
        pg_dir: pg_dir.ok_or("--pg-socket-dir is required")?,
        pg_user,
        pg_db,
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
        let daemon = Daemon::new(store, Arc::new(SystemClock), None);
        daemon.start().await?;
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
