//! PostgreSQL adapter for the Core (REQ-CORE-001, REQ-COM-003, REQ-DAT-002 invariants).
//!
//! Scope of M01 slice 1: migrations, an idempotent command ledger with optimistic revision
//! checks, an ordered per-aggregate event log and a transactional outbox. Authorization,
//! encryption at rest, DB roles and outbox delivery are NOT implemented here yet.

mod audit;
mod delivery;
mod execute;
mod migrate;
mod security;
mod stream;

pub use audit::{Anchor, AuditEvent, AuditReport};
pub use delivery::{OutboxItem, RecoveryReport};
pub use execute::{CommandOutcome, Executed};
pub use security::PrincipalKind;
pub use stream::{StreamBounds, StreamEvent};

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

/// Handle to the PostgreSQL-backed Core store.
#[derive(Clone)]
pub struct Store {
    pool: Pool,
}

impl Store {
    /// Connects over a Unix socket only. Plaintext TCP is refused: TLS support is added with the
    /// private-server profile (REQ-PRV-001, REQ-DEP-002), until then no network path exists.
    pub fn connect(config: &Config, max_connections: usize) -> Result<Self, StoreError> {
        if config.get_hosts().is_empty()
            || config
                .get_hosts()
                .iter()
                .any(|h| !matches!(h, Host::Unix(_)))
        {
            return Err(StoreError::Insecure(
                "only Unix-socket connections are supported",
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
        Ok(Self { pool })
    }

    /// Applies shipped migrations in order, verifying checksums of already-applied ones.
    pub async fn migrate(&self) -> Result<(), StoreError> {
        migrate::run(&self.pool).await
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
