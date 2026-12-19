//! PostgreSQL adapter for the Core (REQ-CORE-001, REQ-COM-003, REQ-DAT-002 invariants).
//!
//! Scope of M01 slice 1: migrations, an idempotent command ledger with optimistic revision
//! checks, an ordered per-aggregate event log and a transactional outbox. Authorization,
//! encryption at rest, DB roles and outbox delivery are NOT implemented here yet.

mod agents;
mod alerts;
mod audit;
mod cognition;
mod connector_account;
mod connectors;
mod conversation;
mod delivery;
mod execute;
mod extensions;
mod goal_steps;
mod goals;
mod grants;
mod graph;
mod inference;
mod memory;
mod migrate;
mod observe;
mod overview;
mod panels;
mod proactive;
mod profile;
mod runs;
mod security;
mod skills;
mod snapshot;
mod stream;
mod sync;
mod tombstone;
mod tool_run;

pub use agents::{LineageRow, StepRow};
pub use alerts::{AlertKind, AlertOutcome, Closure, Incident, Severity};
pub use audit::{Anchor, AuditEvent, AuditReport};
pub use connector_account::AccountRow;
pub use connectors::{Connector, notice_digest};
pub use conversation::{ConversationSummaryRow, Reply, StoredTurn};
pub use delivery::{OutboxItem, RecoveryReport};
pub use execute::{CommandOutcome, Executed};
pub use extensions::Activation;
pub use goal_steps::{StepDef, StepResultRow};
pub use goals::{FireOutcome, GoalRow};
pub use grants::{ApprovalToken, CapDecision, Origin, OriginRule, action_digest};
pub use graph::{ClaimView, Edge};
pub use inference::{Equivalent, Reserve, Slot, UsageInput, UsageSummary};
pub use memory::{MemoryFilter, MemoryRow, NewMemory, Remembered};
pub use observe::{QueueMetrics, TraceEvent};
pub use overview::{ConnectorRow, EngineFacts};
pub use panels::{AuditLine, DeviceRow, GoalSummary, TriggerSummary, owner_only};
pub use runs::{
    AttemptOutcome, CancelReport, Claim, EffectGate, Observation, ReconcileReport, TaskInfo,
};
pub use security::PrincipalKind;
pub use skills::{Proposal, Source};
pub use snapshot::{SnapRun, SnapTask, Snapshot};
pub use stream::{StreamBounds, StreamEvent};
pub use sync::{SyncApplied, SyncMemory, SyncSnapshot};
pub use tombstone::Tombstone;
pub use tool_run::{NewRun, RunRow};

use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod};
use jarvis_domain::DomainError;
use tokio_postgres::{Config, NoTls, config::Host};

/// Store errors. `Rejected` is a typed, client-safe domain refusal; the rest are infrastructure.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The command was refused before any side effect.
    #[error("rejected: {0}")]
    Rejected(DomainError),
    /// Connection pool failure.
    #[error("pool: {0}")]
    Pool(#[from] deadpool_postgres::PoolError),
    /// Database failure.
    #[error("database: {0}")]
    Db(#[from] tokio_postgres::Error),
    /// Pool construction failure.
    #[error("pool configuration: {0}")]
    PoolBuild(String),
    /// Refused insecure configuration (plaintext TCP).
    #[error("insecure database configuration: {0}")]
    Insecure(&'static str),
    /// A stored value violated an invariant the schema should prevent.
    #[error("corrupt state: {0}")]
    Corrupt(&'static str),
    /// The audit chain failed verification (tampering or corruption).
    #[error("audit violation: {0}")]
    AuditViolation(&'static str),
    /// Applied migration differs from the one shipped in this binary.
    #[error("migration {0} checksum mismatch")]
    MigrationChecksum(&'static str),
}

/// True for the only database endpoints the Core accepts: a Unix socket, or on Windows (no Unix sockets in PostgreSQL)
/// a literal loopback address. Names such as `localhost` are refused, since resolution could be redirected (ADR-049).
fn host_is_private(h: &Host) -> bool {
    match h {
        #[cfg(unix)]
        Host::Unix(_) => true,
        #[cfg(windows)]
        Host::Tcp(name) => matches!(name.as_str(), "127.0.0.1" | "::1"),
        #[allow(unreachable_patterns)]
        _ => false,
    }
}

/// Handle to the PostgreSQL-backed Core store.
#[derive(Clone)]
pub struct Store {
    pool: Pool,
    /// Owner connection used only to apply migrations when `pool` runs as the least-privilege runtime role.
    admin: Option<Pool>,
    cipher: Option<std::sync::Arc<jarvis_crypto::Cipher>>,
}

impl Store {
    /// Connects over a Unix socket only. Plaintext TCP is refused: TLS support is added with the
    /// private-server profile (REQ-PRV-001, REQ-DEP-002), until then no network path exists.
    pub fn connect(config: &Config, max_connections: usize) -> Result<Self, StoreError> {
        if config.get_hosts().is_empty() || config.get_hosts().iter().any(|h| !host_is_private(h)) {
            return Err(StoreError::Insecure(
                "only Unix-socket connections (loopback TCP on Windows, ADR-049) are supported",
            ));
        }
        let mgr = Manager::from_config(
            config.clone(),
            NoTls,
            ManagerConfig {
                recycling_method: RecyclingMethod::Fast,
            },
        );
        let pool = Pool::builder(mgr)
            .max_size(max_connections)
            .build()
            .map_err(|e| StoreError::PoolBuild(e.to_string()))?;
        Ok(Self {
            pool,
            admin: None,
            cipher: None,
        })
    }

    /// Like [`Store::connect`], but every working connection assumes `jarvis_core_runtime` (migration 0031): the running Core can
    /// no longer create, alter or drop anything, nor write where no service role may (REQ-DAT-001). Migrations still run through
    /// one separate owner connection, so the role may not exist yet on first start.
    pub fn connect_runtime(config: &Config, max_connections: usize) -> Result<Self, StoreError> {
        use deadpool_postgres::{Hook, HookError};
        let mut s = Self::connect(config, 1)?;
        let mgr = Manager::from_config(
            config.clone(),
            NoTls,
            ManagerConfig {
                recycling_method: RecyclingMethod::Fast,
            },
        );
        let pool = Pool::builder(mgr)
            .max_size(max_connections)
            .post_create(Hook::async_fn(|client, _| {
                Box::pin(async move {
                    client
                        .batch_execute("set role jarvis_core_runtime")
                        .await
                        .map_err(HookError::Backend)
                })
            }))
            .build()
            .map_err(|e| StoreError::PoolBuild(e.to_string()))?;
        s.admin = Some(std::mem::replace(&mut s.pool, pool));
        Ok(s)
    }

    /// Enables encryption at rest for event payloads (REQ-PRV-001). Without it payloads are stored
    /// as given: only tests and tooling may run that way; the daemon always supplies a cipher.
    #[must_use]
    pub fn with_cipher(mut self, cipher: std::sync::Arc<jarvis_crypto::Cipher>) -> Self {
        self.cipher = Some(cipher);
        self
    }

    /// Whether payloads are encrypted at rest.
    #[must_use]
    pub fn encrypts_at_rest(&self) -> bool {
        self.cipher.is_some()
    }

    fn payload_context(event_id: &uuid::Uuid, aggregate_id: &uuid::Uuid, sequence: i64) -> Vec<u8> {
        let mut c = Vec::with_capacity(40);
        c.extend_from_slice(event_id.as_bytes());
        c.extend_from_slice(aggregate_id.as_bytes());
        c.extend_from_slice(&sequence.to_be_bytes());
        c
    }

    pub(crate) fn seal_payload(
        &self,
        event_id: &uuid::Uuid,
        aggregate_id: &uuid::Uuid,
        sequence: i64,
        plaintext: &[u8],
    ) -> Result<Vec<u8>, StoreError> {
        match &self.cipher {
            None => Ok(plaintext.to_vec()),
            Some(c) => c
                .seal(
                    "core.event.payload",
                    &Self::payload_context(event_id, aggregate_id, sequence),
                    plaintext,
                )
                .map_err(|_| StoreError::Corrupt("payload encryption")),
        }
    }

    pub(crate) fn open_payload(
        &self,
        event_id: &uuid::Uuid,
        aggregate_id: &uuid::Uuid,
        sequence: i64,
        stored: Vec<u8>,
    ) -> Result<Vec<u8>, StoreError> {
        match &self.cipher {
            None => Ok(stored),
            Some(c) => c
                .open(
                    "core.event.payload",
                    &Self::payload_context(event_id, aggregate_id, sequence),
                    &stored,
                )
                .map(|z| z.to_vec())
                .map_err(|_| StoreError::Corrupt("event payload failed authentication")),
        }
    }

    /// Applies shipped migrations in order, verifying checksums of already-applied ones.
    pub async fn migrate(&self) -> Result<(), StoreError> {
        migrate::run(self.admin.as_ref().unwrap_or(&self.pool)).await
    }

    /// Readiness probe used by the health service: a trivial round trip (REQ-RUN-002).
    pub async fn ping(&self) -> Result<(), StoreError> {
        let c = self.pool.get().await?;
        c.query_one("select 1", &[]).await?;
        Ok(())
    }

    pub(crate) fn pool(&self) -> &Pool {
        &self.pool
    }
}

#[cfg(test)]
mod host_tests {
    use super::*;

    #[test]
    fn a_remote_or_named_database_host_is_refused() {
        for host in ["10.0.0.5", "db.example.com", "localhost"] {
            let mut cfg = Config::new();
            cfg.host(host);
            assert!(
                matches!(Store::connect(&cfg, 1), Err(StoreError::Insecure(_))),
                "accepted {host}"
            );
        }
    }
}
