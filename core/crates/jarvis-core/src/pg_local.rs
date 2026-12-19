//! A private PostgreSQL cluster owned by this Core, for machines without the Unix-socket setup of the Mac (Windows, ADR-049).
//!
//! `ensure_running` initialises the data directory on first use (`initdb` with SCRAM authentication and a random password
//! held in an owner-only file), starts the server bound to `127.0.0.1` only, on a persisted random port, and returns what
//! the Core needs to connect. It never opens another address and never uses `trust` authentication.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Where the running cluster can be reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalPg {
    /// Loopback TCP port.
    pub port: u16,
    /// Owner-only file holding the `jarvis` role's password.
    pub password_file: PathBuf,
}

/// Why the cluster could not be prepared.
#[derive(Debug, thiserror::Error)]
pub enum PgLocalError {
    /// File or process I/O.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// A PostgreSQL tool failed.
    #[error("{tool} failed: {detail}")]
    Tool {
        /// The tool that failed.
        tool: &'static str,
        /// Its error output (no secret is ever passed on a command line).
        detail: String,
    },
    /// The state on disk is inconsistent.
    #[error("{0}")]
    State(&'static str),
}

fn run(bin: &Path, tool: &'static str, args: &[&std::ffi::OsStr]) -> Result<(), PgLocalError> {
    let mut c = Command::new(bin.join(tool));
    c.args(args);
    #[cfg(not(windows))]
    c.env("LC_ALL", "en_US.UTF-8");
    let out = c.output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(PgLocalError::Tool {
            tool,
            detail: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        })
    }
}

fn free_port() -> Result<u16, PgLocalError> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port())
}

fn write_owner_only(path: &Path, text: &str) -> Result<(), PgLocalError> {
    use std::io::Write;
    let _ = std::fs::remove_file(path);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    let mut f = jarvis_crypto::fsperm::owner_only(&mut o).open(path)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    Ok(())
}

fn is_running(bin: &Path, data: &Path) -> bool {
    let mut c = Command::new(bin.join("pg_ctl"));
    c.arg("-D").arg(data).arg("status");
    #[cfg(not(windows))]
    c.env("LC_ALL", "en_US.UTF-8");
    c.output().is_ok_and(|o| o.status.success())
}

fn start(bin: &Path, data: &Path, state: &Path, port: u16) -> Result<(), PgLocalError> {
    #[allow(unused_mut)]
    let mut opts = format!("-c listen_addresses=127.0.0.1 -c port={port} -c max_connections=50");
    // PostgreSQL on Windows has no Unix sockets; elsewhere the server must not create one either.
    #[cfg(not(windows))]
    opts.push_str(" -c unix_socket_directories=");
    let log = state.join("postgres.log");
    run(
        bin,
        "pg_ctl",
        &[
            "-D".as_ref(),
            data.as_os_str(),
            "-o".as_ref(),
            opts.as_ref(),
            "-w".as_ref(),
            "-l".as_ref(),
            log.as_os_str(),
            "start".as_ref(),
        ],
    )
}

/// Prepares and starts the cluster under `data`, keeping the port and password in `state`; idempotent.
///
/// # Errors
/// A tool is missing or fails, or the state directory is inconsistent (data present, password file gone).
pub fn ensure_running(bin: &Path, data: &Path, state: &Path) -> Result<LocalPg, PgLocalError> {
    std::fs::create_dir_all(state)?;
    jarvis_crypto::fsperm::restrict_dir(state)?;
    let password_file = state.join("pg-password");
    let port_file = state.join("pg-port");
    if data.join("PG_VERSION").exists() {
        if !password_file.exists() {
            return Err(PgLocalError::State(
                "the database exists but its password file is missing",
            ));
        }
    } else {
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw)
            .map_err(|_| PgLocalError::State("random generator unavailable"))?;
        let password: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        write_owner_only(&password_file, &format!("{password}\n"))?;
        if let Some(parent) = data.parent() {
            std::fs::create_dir_all(parent)?;
        }
        run(
            bin,
            "initdb",
            &[
                "-D".as_ref(),
                data.as_os_str(),
                "-U".as_ref(),
                "jarvis".as_ref(),
                "--auth=scram-sha-256".as_ref(),
                "--pwfile".as_ref(),
                password_file.as_os_str(),
                "--locale=C".as_ref(),
                "-E".as_ref(),
                "UTF8".as_ref(),
            ],
        )?;
    }
    let saved = std::fs::read_to_string(&port_file)
        .ok()
        .and_then(|t| t.trim().parse::<u16>().ok());
    let mut port = match saved {
        Some(p) => p,
        None => free_port()?,
    };
    if !is_running(bin, data) {
        if start(bin, data, state, port).is_err() {
            // The saved port may have been taken by another program in the meantime.
            port = free_port()?;
            start(bin, data, state, port)?;
        }
    } else if saved.is_none() {
        return Err(PgLocalError::State(
            "the cluster is running but its port was not recorded",
        ));
    }
    write_owner_only(&port_file, &format!("{port}\n"))?;
    Ok(LocalPg {
        port,
        password_file,
    })
}

/// Stops the cluster (fast shutdown); a cluster that is not running is not an error.
///
/// # Errors
/// `pg_ctl` failed although the cluster is running.
pub fn stop(bin: &Path, data: &Path) -> Result<(), PgLocalError> {
    if !is_running(bin, data) {
        return Ok(());
    }
    run(
        bin,
        "pg_ctl",
        &[
            "-D".as_ref(),
            data.as_os_str(),
            "-m".as_ref(),
            "fast".as_ref(),
            "-w".as_ref(),
            "stop".as_ref(),
        ],
    )
}
