//! Test-only: starts a throwaway PostgreSQL 17 cluster on a Unix socket (real database, no mocks).
//! Binaries: `JARVIS_PG_BIN`, else Homebrew `postgresql@17`, else Debian/Ubuntu paths.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use tokio_postgres::Config;

fn pg_bin() -> PathBuf {
    if let Ok(p) = std::env::var("JARVIS_PG_BIN") {
        return p.into();
    }
    for c in [
        "/opt/homebrew/opt/postgresql@17/bin",
        "/usr/local/opt/postgresql@17/bin",
        "/usr/lib/postgresql/17/bin",
    ] {
        if Path::new(c).join("initdb").exists() {
            return c.into();
        }
    }
    panic!("PostgreSQL binaries not found: install postgresql@17 or set JARVIS_PG_BIN");
}

pub struct Cluster {
    dir: tempfile::TempDir,
    bin: PathBuf,
}

impl Cluster {
    #[must_use]
    pub fn start() -> Self {
        let bin = pg_bin();
        let dir = tempfile::Builder::new()
            .prefix("jpg")
            .tempdir_in("/tmp")
            .unwrap();
        let data = dir.path().join("data");
        let run = |prog: &str, args: &[&str]| {
            let out = Command::new(bin.join(prog))
                .args(args)
                // A valid LC_ALL is required on macOS or the postmaster aborts as "multithreaded".
                .env("LC_ALL", "en_US.UTF-8")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{prog} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run(
            "initdb",
            &[
                "-D",
                data.to_str().unwrap(),
                "-U",
                "jarvis",
                "--auth-local=trust",
                "--locale=C",
                "-E",
                "UTF8",
            ],
        );
        let opts = format!(
            "-c listen_addresses= -c unix_socket_directories={} -c fsync=off -c max_connections=50",
            dir.path().display()
        );
        run(
            "pg_ctl",
            &[
                "-D",
                data.to_str().unwrap(),
                "-o",
                &opts,
                "-w",
                "-l",
                dir.path().join("log").to_str().unwrap(),
                "start",
            ],
        );
        Self { dir, bin }
    }

    #[must_use]
    pub fn config(&self) -> Config {
        let mut c = Config::new();
        c.host_path(self.dir.path())
            .user("jarvis")
            .dbname("postgres");
        c
    }

    /// Stops the server abruptly, simulating a database outage.
    pub fn stop(&self) {
        let _ = Command::new(self.bin.join("pg_ctl"))
            .args([
                "-D",
                self.dir.path().join("data").to_str().unwrap(),
                "-m",
                "immediate",
                "-w",
                "stop",
            ])
            .env("LC_ALL", "en_US.UTF-8")
            .output();
    }

    /// Starts the stopped server again on the same data directory (crash recovery runs).
    pub fn restart(&self) {
        let data = self.dir.path().join("data");
        let opts = format!(
            "-c listen_addresses= -c unix_socket_directories={} -c fsync=off -c max_connections=50",
            self.dir.path().display()
        );
        let out = Command::new(self.bin.join("pg_ctl"))
            .args([
                "-D",
                data.to_str().unwrap(),
                "-o",
                &opts,
                "-w",
                "-l",
                self.dir.path().join("log2").to_str().unwrap(),
                "start",
            ])
            .env("LC_ALL", "en_US.UTF-8")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "restart failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[must_use]
    pub fn bin(&self) -> &Path {
        &self.bin
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        self.dir.path()
    }
}

impl Drop for Cluster {
    fn drop(&mut self) {
        self.stop();
    }
}
