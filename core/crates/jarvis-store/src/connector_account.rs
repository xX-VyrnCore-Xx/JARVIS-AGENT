//! Connector accounts, lifecycle and sync ledger (REQ-INTG-002, REQ-INTG-003, REQ-INTG-005).
//!
//! The client configuration and tokens are sealed per row. Lifecycle changes go through
//! `jarvis_domain::oauth::next`, so an illegal transition is rejected without touching the row.

use jarvis_domain::oauth::{ConnState, Event, next};
use time::OffsetDateTime;
use tokio_postgres::Row;

use crate::audit::{AuditEvent, append};
use crate::{Store, StoreError};

/// A connector account as the Core sees it (secrets stay sealed; use the dedicated getters).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    /// Provider id.
    pub provider: String,
    /// Lifecycle state.
    pub state: ConnState,
    /// Granted scopes, space separated.
    pub granted_scopes: String,
    /// Requested scopes, space separated.
    pub requested_scopes: String,
    /// Changes whenever granted scopes change.
    pub scope_revision: i64,
    /// Short note.
    pub detail: String,
    /// A client configuration is stored.
    pub has_client: bool,
    /// Access token expiry, Unix seconds.
    pub access_expires_at: Option<i64>,
}

const COLS: &str = "provider, state, granted_scopes, requested_scopes, scope_revision, detail, client_sealed is not null, extract(epoch from access_expires_at)::bigint";

fn account(r: &Row) -> Result<AccountRow, StoreError> {
    Ok(AccountRow {
        provider: r.get(0),
        state: ConnState::parse(&r.get::<_, String>(1))
            .ok_or(StoreError::Corrupt("connector state"))?,
        granted_scopes: r.get(2),
        requested_scopes: r.get(3),
        scope_revision: r.get(4),
        detail: r.get(5),
        has_client: r.get(6),
        access_expires_at: r.get(7),
    })
}

fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}

impl Store {
    fn seal_conn(
        &self,
        provider: &str,
        principal: &str,
        what: &str,
        text: &str,
    ) -> Result<Vec<u8>, StoreError> {
        match &self.cipher {
            None => Ok(text.as_bytes().to_vec()),
            Some(c) => c
                .seal(
                    &format!("core.connector.{what}"),
                    format!("{provider}|{principal}").as_bytes(),
                    text.as_bytes(),
                )
                .map_err(|_| StoreError::Corrupt("connector encryption")),
        }
    }

    fn open_conn(
        &self,
        provider: &str,
        principal: &str,
        what: &str,
        stored: &[u8],
    ) -> Result<String, StoreError> {
        let bytes = match &self.cipher {
            None => stored.to_vec(),
            Some(c) => c
                .open(
                    &format!("core.connector.{what}"),
                    format!("{provider}|{principal}").as_bytes(),
                    stored,
                )
                .map(|z| z.to_vec())
                .map_err(|_| StoreError::Corrupt("connector secret failed authentication"))?,
        };
        String::from_utf8(bytes).map_err(|_| StoreError::Corrupt("connector secret is not UTF-8"))
    }

    /// The account, or `None` while nothing was ever configured.
    pub async fn connector_account(
        &self,
        provider: &str,
        principal: &str,
    ) -> Result<Option<AccountRow>, StoreError> {
        let c = self.pool().get().await?;
        c.query_opt(&format!("select {COLS} from core.connector_account where provider = $1 and principal_id = $2"), &[&provider, &principal])
            .await?
            .map(|r| account(&r))
            .transpose()
    }

    /// Stores an imported client configuration (sealed) and moves the account to DISCONNECTED.
    pub async fn connector_set_client(
        &self,
        provider: &str,
        principal: &str,
        client_json: &str,
        now: OffsetDateTime,
    ) -> Result<AccountRow, StoreError> {
        let sealed = self.seal_conn(provider, principal, "client", client_json)?;
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let cur = tx
            .query_opt("select state from core.connector_account where provider = $1 and principal_id = $2 for update", &[&provider, &principal])
            .await?
            .map(|r| ConnState::parse(&r.get::<_, String>(0)).ok_or(StoreError::Corrupt("connector state")))
            .transpose()?;
        let to = match cur {
            None => ConnState::Disconnected,
            Some(s) => next(s, Event::ClientImported).ok_or(StoreError::Corrupt(
                "client import not allowed in this state",
            ))?,
        };
        tx.execute(
            "insert into core.connector_account (provider, principal_id, state, client_sealed, created_at, updated_at)
             values ($1, $2, $3, $4, $5, $5)
             on conflict (provider, principal_id) do update set state = $3, client_sealed = $4, tokens_sealed = null,
               granted_scopes = '', access_expires_at = null, revision = core.connector_account.revision + 1, updated_at = $5",
            &[&provider, &principal, &to.as_str(), &sealed, &now],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: principal,
                action: "connector.client_imported",
                subject: provider,
                outcome: "stored",
            },
            now,
        )
        .await?;
        let r = tx.query_one(&format!("select {COLS} from core.connector_account where provider = $1 and principal_id = $2"), &[&provider, &principal]).await?;
        tx.commit().await?;
        account(&r)
    }

    /// The imported client configuration, opened.
    pub async fn connector_client(
        &self,
        provider: &str,
        principal: &str,
    ) -> Result<Option<String>, StoreError> {
        let c = self.pool().get().await?;
        let Some(r) = c.query_opt("select client_sealed from core.connector_account where provider = $1 and principal_id = $2", &[&provider, &principal]).await? else {
            return Ok(None);
        };
        r.get::<_, Option<Vec<u8>>>(0)
            .map(|b| self.open_conn(provider, principal, "client", &b))
            .transpose()
    }

    /// The stored tokens as JSON, opened.
    pub async fn connector_tokens(
        &self,
        provider: &str,
        principal: &str,
    ) -> Result<Option<String>, StoreError> {
        let c = self.pool().get().await?;
        let Some(r) = c.query_opt("select tokens_sealed from core.connector_account where provider = $1 and principal_id = $2", &[&provider, &principal]).await? else {
            return Ok(None);
        };
        r.get::<_, Option<Vec<u8>>>(0)
            .map(|b| self.open_conn(provider, principal, "tokens", &b))
            .transpose()
    }

    /// Applies a lifecycle event. An event not allowed from the current state is an error and
    /// changes nothing. Returns the new account.
    pub async fn connector_apply(
        &self,
        provider: &str,
        principal: &str,
        event: Event,
        detail: &str,
        now: OffsetDateTime,
    ) -> Result<AccountRow, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let Some(cur) = tx
            .query_opt("select state from core.connector_account where provider = $1 and principal_id = $2 for update", &[&provider, &principal])
            .await?
        else {
            return Err(StoreError::Corrupt("connector is not configured"));
        };
        let from = ConnState::parse(&cur.get::<_, String>(0))
            .ok_or(StoreError::Corrupt("connector state"))?;
        let to = next(from, event).ok_or(StoreError::Corrupt("transition not allowed"))?;
        let drop_tokens = matches!(
            to,
            ConnState::Disconnected | ConnState::Revoked | ConnState::ReauthRequired
        );
        tx.execute(
            "update core.connector_account set state = $3, detail = $4, revision = revision + 1, updated_at = $5,
               tokens_sealed = case when $6 then null else tokens_sealed end,
               granted_scopes = case when $6 then '' else granted_scopes end,
               access_expires_at = case when $6 then null else access_expires_at end,
               scope_revision = case when $6 and granted_scopes <> '' then scope_revision + 1 else scope_revision end
             where provider = $1 and principal_id = $2",
            &[&provider, &principal, &to.as_str(), &short(detail), &now, &drop_tokens],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: principal,
                action: "connector.state",
                subject: provider,
                outcome: to.as_str(),
            },
            now,
        )
        .await?;
        let r = tx.query_one(&format!("select {COLS} from core.connector_account where provider = $1 and principal_id = $2"), &[&provider, &principal]).await?;
        tx.commit().await?;
        account(&r)
    }

    /// Records the scopes the owner is being asked for.
    pub async fn connector_set_requested(
        &self,
        provider: &str,
        principal: &str,
        scopes: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        c.execute("update core.connector_account set requested_scopes = $3, updated_at = $4 where provider = $1 and principal_id = $2", &[&provider, &principal, &scopes, &now]).await?;
        Ok(())
    }

    /// Saves tokens (sealed), the granted scopes and the access-token expiry; the scope revision moves
    /// when the granted set changed.
    pub async fn connector_save_tokens(
        &self,
        provider: &str,
        principal: &str,
        tokens_json: &str,
        granted: &str,
        expires_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let sealed = self.seal_conn(provider, principal, "tokens", tokens_json)?;
        let c = self.pool().get().await?;
        c.execute(
            "update core.connector_account set tokens_sealed = $3, access_expires_at = $5, updated_at = $6,
               scope_revision = case when granted_scopes <> $4 then scope_revision + 1 else scope_revision end,
               granted_scopes = $4
             where provider = $1 and principal_id = $2",
            &[&provider, &principal, &sealed, &granted, &expires_at, &now],
        )
        .await?;
        Ok(())
    }

    /// Deletes the client configuration too (owner choice on disconnect).
    pub async fn connector_forget_client(
        &self,
        provider: &str,
        principal: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute("update core.connector_account set client_sealed = null, tokens_sealed = null, granted_scopes = '', access_expires_at = null, state = 'UNCONFIGURED', updated_at = $3 where provider = $1 and principal_id = $2", &[&provider, &principal, &now]).await?;
        append(
            &tx,
            &AuditEvent {
                actor: principal,
                action: "connector.client_forgotten",
                subject: provider,
                outcome: "deleted",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Ingests one external event once. Returns false for a duplicate; the cursor and the event commit together.
    pub async fn sync_ingest(
        &self,
        provider: &str,
        principal: &str,
        stream: &str,
        external_id: &str,
        cursor: &str,
        now: OffsetDateTime,
    ) -> Result<bool, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let n = tx
            .execute(
                "insert into core.sync_event (provider, principal_id, external_id, stream, ingested_at) values ($1,$2,$3,$4,$5) on conflict do nothing",
                &[&provider, &principal, &external_id, &stream, &now],
            )
            .await?;
        if n == 1 {
            tx.execute(
                "insert into core.sync_cursor (provider, principal_id, stream, cursor, updated_at) values ($1,$2,$3,$4,$5)
                 on conflict (provider, principal_id, stream) do update set cursor = $4, updated_at = $5",
                &[&provider, &principal, &stream, &cursor, &now],
            )
            .await?;
        }
        tx.commit().await?;
        Ok(n == 1)
    }

    /// The persisted cursor of a stream.
    pub async fn sync_cursor(
        &self,
        provider: &str,
        principal: &str,
        stream: &str,
    ) -> Result<Option<String>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt("select cursor from core.sync_cursor where provider = $1 and principal_id = $2 and stream = $3", &[&provider, &principal, &stream]).await?.map(|r| r.get(0)))
    }
}
