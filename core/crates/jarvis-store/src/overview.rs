//! Read-only facts for the dashboard overview and owner bootstrap (no payloads, no secrets).

use jarvis_domain::Effect;
use time::OffsetDateTime;

use crate::{PrincipalKind, Store, StoreError};

/// A registered destination as the owner sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectorRow {
    /// Host.
    pub host: String,
    /// Port.
    pub port: u16,
    /// Allowed purposes.
    pub purposes: Vec<String>,
    /// Whether the owner enabled it.
    pub enabled: bool,
}

impl Store {
    /// Registers the local owner principal if absent and makes sure it may perform `actions`.
    /// Idempotent: a restart neither duplicates rules nor widens anything.
    pub async fn ensure_owner(
        &self,
        id: &str,
        actions: &[&str],
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let exists = {
            let c = self.pool().get().await?;
            c.query_opt(
                "select 1 from security.principal where principal_id = $1",
                &[&id],
            )
            .await?
            .is_some()
        };
        if !exists {
            self.register_principal(id, PrincipalKind::OwnerDevice, now)
                .await?;
        }
        for a in actions {
            let has = {
                let c = self.pool().get().await?;
                c.query_opt("select 1 from security.rule where principal_id = $1 and action = $2 and effect = 'allow'", &[&id, a]).await?.is_some()
            };
            if !has {
                self.add_rule(id, a, Effect::Allow, now).await?;
            }
        }
        Ok(())
    }

    /// Every registered connector.
    pub async fn list_connectors(&self) -> Result<Vec<ConnectorRow>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query("select host, port, purposes, enabled_at is not null from integration.connector order by host, port", &[])
            .await?
            .iter()
            .map(|r| ConnectorRow {
                host: r.get(0),
                port: u16::try_from(r.get::<_, i32>(1)).unwrap_or(0),
                purposes: r.get(2),
                enabled: r.get(3),
            })
            .collect())
    }

    /// One-time approvals that were issued, not yet consumed and not expired.
    pub async fn pending_approvals(&self, now: OffsetDateTime) -> Result<i64, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_one(
            "select count(*) from security.approval where consumed_at is null and expires_at > $1",
            &[&now],
        )
        .await?
        .get(0))
    }

    /// Size of the database on disk.
    pub async fn database_size_bytes(&self) -> Result<i64, StoreError> {
        let c = self.pool().get().await?;
        Ok(
            c.query_one("select pg_database_size(current_database())", &[])
                .await?
                .get(0),
        )
    }

    /// Counts the owner sees around the Core: everything is read from the database in one round trip.
    pub async fn engine_facts(&self, now: time::OffsetDateTime) -> Result<EngineFacts, StoreError> {
        let c = self.pool().get().await?;
        let r = c
            .query_one(
                "select (select count(*) from core.memory where expires_at is null or expires_at > $1),
                        (select count(*) from core.agent_manifest where state = 'APPROVED'),
                        (select count(*) from core.agent_manifest),
                        (select count(*) from core.goal where state = 'ACTIVE'),
                        (select count(*) from core.goal),
                        (select count(*) from core.tool_run where created_at > $1 - interval '24 hours'),
                        (select seq from security.audit_head)",
                &[&now],
            )
            .await?;
        let n = |i: usize| u64::try_from(r.get::<_, i64>(i)).unwrap_or(0);
        Ok(EngineFacts {
            memories: n(0),
            agents_approved: n(1),
            agents_total: n(2),
            goals_active: n(3),
            goals_total: n(4),
            tool_runs_24h: n(5),
            audit_records: n(6),
        })
    }
}

/// See [`Store::engine_facts`].
#[derive(Debug, Clone, Copy, Default)]
pub struct EngineFacts {
    /// Live memories (not expired).
    pub memories: u64,
    /// Agents the owner approved.
    pub agents_approved: u64,
    /// Agents of any state.
    pub agents_total: u64,
    /// Goals in state ACTIVE.
    pub goals_active: u64,
    /// All goals.
    pub goals_total: u64,
    /// Tool runs created in the last 24 hours.
    pub tool_runs_24h: u64,
    /// Length of the audit chain.
    pub audit_records: u64,
}
