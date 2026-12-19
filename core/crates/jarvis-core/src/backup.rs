//! Encrypted backups and verified restores (REQ-PRV-004, REQ-DAT-005).
//!
//! * A backup is `pg_dump` output piped straight through authenticated chunk encryption into a
//!   0600 file: no plaintext artifact ever touches the disk.
//! * The backup keyring is a separate file from the data keyring (separately recoverable). Rotating
//!   it keeps older keys so older backups stay restorable until their key is retired on purpose.
//! * A sidecar `<backup>.tombstones` carries the deletion ledger. A restore re-applies the newest
//!   ledger available so obsolete restored records cannot resurface.
//! * A restore builds a NEW database, verifies the migration checksums and the audit chain, and
//!   drops the database again on any failure.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use jarvis_crypto::{Cipher, CryptoError, open_stream, seal_stream};
use jarvis_store::{Store, StoreError, Tombstone};
use time::OffsetDateTime;

const PURPOSE: &str = "backup.dump";
const PURPOSE_TOMBS: &str = "backup.tombstones";

/// Backup/restore failures.
#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    /// Encryption, authentication or key problem.
    #[error("crypto: {0}")]
    Crypto(#[from] CryptoError),
    /// File I/O.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// A PostgreSQL tool failed.
    #[error("{0} failed")]
    Tool(&'static str),
    /// The restored data failed verification.
    #[error("verification failed: {0}")]
    Verify(String),
    /// Storage.
    #[error("store: {0}")]
    Store(#[from] StoreError),
    /// Configuration.
    #[error("{0}")]
    Config(&'static str),
}

/// Where the PostgreSQL client tools live and how to reach the cluster.
#[derive(Clone)]
pub struct PgTools {
    /// Directory with `pg_dump`, `psql`, `createdb`, `dropdb`.
    pub bin: PathBuf,
    /// Connection settings (Unix socket host and user; the database name is overridden).
    pub config: tokio_postgres::Config,
}

impl PgTools {
    /// The `-h` value (socket directory, or a loopback address on Windows) and, for TCP, the `-p` port.
    fn endpoint(&self) -> Result<(std::ffi::OsString, Option<u16>), BackupError> {
        match self.config.get_hosts().first() {
            #[cfg(unix)]
            Some(tokio_postgres::config::Host::Unix(p)) => Ok((p.as_os_str().to_owned(), None)),
            #[cfg(windows)]
            Some(tokio_postgres::config::Host::Tcp(h))
                if matches!(h.as_str(), "127.0.0.1" | "::1") =>
            {
                Ok((h.into(), self.config.get_ports().first().copied()))
            }
            _ => Err(BackupError::Config(
                "a Unix-socket PostgreSQL host (loopback address on Windows) is required",
            )),
        }
    }

    fn cmd(&self, tool: &str) -> Result<Command, BackupError> {
        let mut c = Command::new(self.bin.join(tool));
        let (host, port) = self.endpoint()?;
        c.arg("-h").arg(host);
        if let Some(p) = port {
            c.arg("-p").arg(p.to_string());
        }
        if let Some(pw) = self.config.get_password() {
            c.env("PGPASSWORD", String::from_utf8_lossy(pw).into_owned());
        }
        if let Some(u) = self.config.get_user() {
            c.arg("-U").arg(u);
        }
        c.env("LC_ALL", "en_US.UTF-8");
        Ok(c)
    }
}

/// Result of a backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupInfo {
    /// Plaintext bytes dumped.
    pub plaintext_bytes: u64,
    /// Tombstones recorded in the sidecar.
    pub tombstones: usize,
}

/// Result of a verified restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreReport {
    /// Audit records verified in the restored database.
    pub audit_records: i64,
    /// Records purged because a tombstone said they were deleted.
    pub purged: u64,
}

fn sidecar(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".tombstones");
    s.into()
}

fn encode_tombstones(t: &[Tombstone]) -> String {
    t.iter()
        .map(|x| format!("{}\t{}\t{}\n", x.kind, x.subject_id, x.deleted_at_unix))
        .collect()
}

fn decode_tombstones(s: &str) -> Vec<Tombstone> {
    s.lines()
        .filter_map(|l| {
            let mut p = l.split('\t');
            Some(Tombstone {
                kind: p.next()?.to_owned(),
                subject_id: p.next()?.to_owned(),
                deleted_at_unix: p.next()?.parse().ok()?,
            })
        })
        .collect()
}

fn create_private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    jarvis_crypto::fsperm::owner_only(&mut opts).open(path)
}

/// Dumps `db`, encrypts it with `cipher` and writes it to `out` (which must not exist).
pub async fn create_backup(
    tools: &PgTools,
    db: &str,
    cipher: &Arc<Cipher>,
    store: &Store,
    out: &Path,
) -> Result<BackupInfo, BackupError> {
    let tombstones = store.tombstones().await?;
    let (tools, db, cipher, out) = (tools.clone(), db.to_owned(), cipher.clone(), out.to_owned());
    let tombs = tombstones.clone();
    let bytes = tokio::task::spawn_blocking(move || -> Result<u64, BackupError> {
        let partial = out.with_extension("partial");
        let file = create_private(&partial)?;
        let mut child = tools
            .cmd("pg_dump")?
            .args(["--no-owner", "-Fp", "-d", &db])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = child.stdout.take().ok_or(BackupError::Tool("pg_dump"))?;
        let sealed = seal_stream(&cipher, PURPOSE, stdout, std::io::BufWriter::new(&file));
        let status = child.wait()?;
        match (sealed, status.success()) {
            (Ok(n), true) => {
                file.sync_all()?;
                std::fs::rename(&partial, &out)?;
                let mut side = create_private(&sidecar(&out))?;
                let sealed =
                    cipher.seal(PURPOSE_TOMBS, b"", encode_tombstones(&tombs).as_bytes())?;
                side.write_all(&sealed)?;
                side.sync_all()?;
                Ok(n)
            }
            (r, _) => {
                let _ = std::fs::remove_file(&partial);
                r?;
                Err(BackupError::Tool("pg_dump"))
            }
        }
    })
    .await
    .map_err(|_| BackupError::Tool("backup task"))??;
    Ok(BackupInfo {
        plaintext_bytes: bytes,
        tombstones: tombstones.len(),
    })
}

/// Reads and authenticates a tombstone sidecar.
pub fn read_tombstones(cipher: &Cipher, backup: &Path) -> Result<Vec<Tombstone>, BackupError> {
    let sealed = std::fs::read(sidecar(backup))?;
    let pt = cipher.open(PURPOSE_TOMBS, b"", &sealed)?;
    Ok(decode_tombstones(&String::from_utf8_lossy(&pt)))
}

// Roles are cluster-wide, so a dump never carries them: on a new machine they are created here, including the runtime role the
// daemon assumes (migration 0031) and the membership that lets the database user `SET ROLE` into it.
const ENSURE_ROLES: &str = "do $$ declare r text; begin \
    foreach r in array array['jarvis_worker','jarvis_core_writer','jarvis_security_writer','jarvis_core_runtime'] loop \
    if not exists (select 1 from pg_roles where rolname = r) then execute format('create role %I nologin', r); \
    end if; end loop; end $$; \
    grant jarvis_core_writer, jarvis_security_writer, jarvis_worker to jarvis_core_runtime; \
    grant jarvis_core_runtime to current_user;";

/// Restores `backup` into a NEW database `target`, re-applies tombstones from `extra_tombstones`
/// (typically the newest sidecar) plus the backup's own, then verifies migrations and the audit
/// chain. On any failure the new database is dropped and nothing is left behind.
pub async fn restore_backup(
    tools: &PgTools,
    cipher: &Arc<Cipher>,
    backup: &Path,
    target: &str,
    extra_tombstones: &[Tombstone],
    now: OffsetDateTime,
) -> Result<RestoreReport, BackupError> {
    if target.is_empty()
        || !target
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(BackupError::Config(
            "target database name must be [A-Za-z0-9_]+",
        ));
    }
    let own = read_tombstones(cipher, backup).unwrap_or_default();
    let (t2, c2, b2, target2) = (
        tools.clone(),
        cipher.clone(),
        backup.to_owned(),
        target.to_owned(),
    );
    let drop_target = {
        let (t, target) = (tools.clone(), target.to_owned());
        move || {
            if let Ok(mut c) = t.cmd("dropdb") {
                let _ = c
                    .args(["--if-exists", &target])
                    .stderr(Stdio::null())
                    .status();
            }
        }
    };
    let loaded = tokio::task::spawn_blocking(move || -> Result<(), BackupError> {
        if !t2
            .cmd("createdb")?
            .arg(&target2)
            .stderr(Stdio::null())
            .status()?
            .success()
        {
            return Err(BackupError::Tool("createdb"));
        }
        let ok = t2
            .cmd("psql")?
            .args([
                "-d",
                "postgres",
                "-v",
                "ON_ERROR_STOP=1",
                "-q",
                "-c",
                ENSURE_ROLES,
            ])
            .stderr(Stdio::null())
            .status()?
            .success();
        if !ok {
            return Err(BackupError::Tool("psql roles"));
        }
        let mut child = t2
            .cmd("psql")?
            .args([
                "-d",
                &target2,
                "-v",
                "ON_ERROR_STOP=1",
                "--single-transaction",
                "-q",
                "-f",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = child.stdin.take().ok_or(BackupError::Tool("psql"))?;
        let streamed = open_stream(&c2, PURPOSE, std::fs::File::open(&b2)?, stdin);
        if streamed.is_err() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        streamed?;
        if status.success() {
            Ok(())
        } else {
            Err(BackupError::Tool("psql restore"))
        }
    })
    .await
    .map_err(|_| BackupError::Tool("restore task"))?;
    if let Err(e) = loaded {
        drop_target();
        return Err(e);
    }
    let verified = async {
        let mut cfg = tools.config.clone();
        cfg.dbname(target);
        let s = Store::connect(&cfg, 4)?;
        s.migrate().await?; // fails on any migration checksum mismatch
        let mut all = own;
        all.extend_from_slice(extra_tombstones);
        let purged = s.apply_tombstones(&all, now).await?;
        s.release_restored_lease().await?;
        let report = s
            .verify_audit(None)
            .await
            .map_err(|e| BackupError::Verify(e.to_string()))?;
        Ok::<_, BackupError>(RestoreReport {
            audit_records: report.records,
            purged,
        })
    }
    .await;
    if verified.is_err() {
        drop_target();
    }
    verified
}
