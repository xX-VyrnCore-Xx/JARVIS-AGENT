//! `jarvis-core` daemon entry point.
//!
//! Usage: `jarvis-core --socket <path> --pg-socket-dir <dir> [--pg-user jarvis] [--pg-db postgres]
//! [--lease-ttl-secs 30]
//! [--worker-socket <path>] [--remote-listen ip:port --identity-dir <dir>]   (opt-in; never a wildcard address; `init-identity <dir>` first)
//! --key-file <path>   (keyring, mode 0600; create one with `jarvis-core init-keys <path>`)`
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
    key_file: PathBuf,
    remote: Option<(std::net::SocketAddr, PathBuf)>,
    worker_socket: Option<PathBuf>,
}

fn parse() -> Result<Args, String> {
    let (mut socket, mut pg_dir, mut pg_user, mut pg_db) =
        (None, None, "jarvis".to_owned(), "postgres".to_owned());
    let mut lease_ttl_secs = 30i64;
    let mut key_file = None;
    let mut worker_socket = None;
    let (mut remote_addr, mut identity_dir) = (None, None);
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--socket" => socket = Some(PathBuf::from(val()?)),
            "--pg-socket-dir" => pg_dir = Some(PathBuf::from(val()?)),
            "--pg-user" => pg_user = val()?,
            "--pg-db" => pg_db = val()?,
            "--key-file" => key_file = Some(PathBuf::from(val()?)),
            "--worker-socket" => worker_socket = Some(PathBuf::from(val()?)),
            "--remote-listen" => {
                remote_addr = Some(
                    val()?
                        .parse::<std::net::SocketAddr>()
                        .map_err(|_| "--remote-listen must be ip:port")?,
                );
            }
            "--identity-dir" => identity_dir = Some(PathBuf::from(val()?)),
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
        worker_socket,
        remote: match (remote_addr, identity_dir) {
            (Some(a), Some(d)) => Some((a, d)),
            (None, _) => None,
            (Some(_), None) => return Err("--remote-listen requires --identity-dir".into()),
        },
        key_file: key_file.ok_or("--key-file is required (encryption at rest is mandatory)")?,
    })
}

fn init_keys(path: &std::path::Path) -> std::process::ExitCode {
    let result = jarvis_crypto::Keyring::generate(1).and_then(|r| r.save(path));
    match result {
        Ok(()) => {
            println!(
                "keyring written to {} (mode 0600); back it up separately",
                path.display()
            );
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// `backup <out>` / `restore <in> --target-db <name> [--tombstones <newer backup>]`; flags:
/// `--backup-keys <keyring> --pg-bin <dir> --pg-socket-dir <dir> [--pg-user u] [--pg-db db]`.
async fn backup_cli(argv: &[String]) -> std::process::ExitCode {
    use jarvis_core::backup::{PgTools, create_backup, read_tombstones, restore_backup};
    let usage = || {
        eprintln!(
            "usage: jarvis-core backup <out> | restore <in> --target-db <name> [--tombstones <newer backup>]  --backup-keys <keyring> --pg-bin <dir> --pg-socket-dir <dir> [--pg-user u] [--pg-db db]"
        );
        std::process::ExitCode::from(2)
    };
    let Some(file) = argv.get(1).map(PathBuf::from) else {
        return usage();
    };
    let (mut keys, mut bin, mut dir, mut user, mut db, mut target, mut newer) = (
        None,
        None,
        None,
        "jarvis".to_owned(),
        "postgres".to_owned(),
        None,
        None,
    );
    let mut it = argv.iter().skip(2);
    while let Some(k) = it.next() {
        let Some(v) = it.next() else { return usage() };
        match k.as_str() {
            "--backup-keys" => keys = Some(PathBuf::from(v)),
            "--pg-bin" => bin = Some(PathBuf::from(v)),
            "--pg-socket-dir" => dir = Some(PathBuf::from(v)),
            "--pg-user" => user.clone_from(v),
            "--pg-db" => db.clone_from(v),
            "--target-db" => target = Some(v.clone()),
            "--tombstones" => newer = Some(PathBuf::from(v)),
            _ => return usage(),
        }
    }
    let (Some(keys), Some(bin), Some(dir)) = (keys, bin, dir) else {
        return usage();
    };
    let mut cfg = tokio_postgres::Config::new();
    cfg.host_path(&dir).user(&user).dbname(&db);
    let tools = PgTools {
        bin,
        config: cfg.clone(),
    };
    let run = async {
        let cipher = Arc::new(jarvis_crypto::Cipher::new(jarvis_crypto::Keyring::load(
            &keys,
        )?));
        if argv[0] == "backup" {
            let store = Store::connect(&cfg, 2)?;
            let info = create_backup(&tools, &db, &cipher, &store, &file).await?;
            println!(
                "backup written: {} plaintext bytes, {} tombstones",
                info.plaintext_bytes, info.tombstones
            );
        } else {
            let Some(target) = target else {
                return Err("--target-db is required".into());
            };
            let extra = match newer {
                Some(p) => read_tombstones(&cipher, &p)?,
                None => Vec::new(),
            };
            let r = restore_backup(
                &tools,
                &cipher,
                &file,
                &target,
                &extra,
                time::OffsetDateTime::now_utc(),
            )
            .await?;
            println!(
                "restored into {target}: {} audit records verified, {} records purged by tombstones",
                r.audit_records, r.purged
            );
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    };
    match run.await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().map(String::as_str) == Some("init-identity") {
        let Some(dir) = argv.get(1) else {
            eprintln!("usage: jarvis-core init-identity <dir>");
            return std::process::ExitCode::from(2);
        };
        let res = jarvis_core::tls::Identity::generate("jarvis-core").and_then(|id| {
            id.save(std::path::Path::new(dir), "core")?;
            Ok(id.fingerprint())
        });
        return match res {
            Ok(fp) => {
                println!(
                    "core fingerprint (give to the device out of band): {}",
                    jarvis_core::tls::fingerprint_hex(&fp)
                );
                std::process::ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("error: {e}");
                std::process::ExitCode::FAILURE
            }
        };
    }
    if matches!(argv.first().map(String::as_str), Some("backup" | "restore")) {
        return backup_cli(&argv).await;
    }
    if argv.first().map(String::as_str) == Some("init-keys") {
        return match argv.get(1) {
            Some(p) => init_keys(std::path::Path::new(p)),
            None => {
                eprintln!("usage: jarvis-core init-keys <path>");
                std::process::ExitCode::from(2)
            }
        };
    }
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
        let ring = jarvis_crypto::Keyring::load(&args.key_file)?;
        let store =
            Store::connect(&cfg, 16)?.with_cipher(Arc::new(jarvis_crypto::Cipher::new(ring)));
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
        let remote = match &args.remote {
            None => None,
            Some((addr, dir)) => {
                let id = jarvis_core::tls::Identity::load(dir, "core")?;
                let cfg = jarvis_core::tls::server_config(&id)?;
                let listener = jarvis_core::remote::bind(*addr).await?;
                tracing::info!(%addr, "remote listener enabled (mutual TLS, pinned identities)");
                let d = daemon.clone();
                Some(tokio::spawn(async move {
                    d.serve_remote(listener, cfg, std::future::pending::<()>())
                        .await
                }))
            }
        };
        let workers = args.worker_socket.as_ref().map(|p| {
            let (d, p) = (daemon.clone(), p.clone());
            tokio::spawn(async move { d.serve_workers(&p, std::future::pending::<()>()).await })
        });
        let served = daemon.serve(&args.socket, stop).await;
        daemon.request_stop();
        if let Some(r) = remote {
            let _ = r.await;
        }
        if let Some(w) = workers {
            let _ = w.await;
        }
        served?;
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
