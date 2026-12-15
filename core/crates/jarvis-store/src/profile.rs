//! Stored user profile (REQ-USR-001..003): attributes live on memory records, resolution is a pure rule.

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::DomainError;
use jarvis_domain::profile::{self, Candidate, Field};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::audit::{AuditEvent, append};
use crate::{Store, StoreError};

impl Store {
    /// Names a `user` memory as an attribute of the profile (`language`, `tone`, `diet`, ...).
    pub async fn set_memory_attribute(
        &self,
        principal: &str,
        id: Uuid,
        key: &str,
    ) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        let n = c
            .execute(
                "update core.memory set attr_key = $3 where memory_id = $1 and principal_id = $2 and mtype = 'user'",
                &[&id, &principal, &key],
            )
            .await
            .map_err(|_| {
                StoreError::Rejected(DomainError { class: ErrorClass::InvalidArgument, code: "profile.bad_key", message: "invalid attribute key", retryable: false })
            })?;
        if n == 0 {
            return Err(StoreError::Rejected(DomainError {
                class: ErrorClass::InvalidArgument,
                code: "profile.unknown",
                message: "no such user memory",
                retryable: false,
            }));
        }
        Ok(())
    }

    /// Turns personalization on or off for a principal. Off means no profile is built or used.
    pub async fn set_personalization(
        &self,
        principal: &str,
        enabled: bool,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute(
            "insert into core.personalization (principal_id, enabled, updated_at) values ($1,$2,$3)
             on conflict (principal_id) do update set enabled = excluded.enabled, updated_at = excluded.updated_at",
            &[&principal, &enabled, &now],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: principal,
                action: "personalization.changed",
                subject: principal,
                outcome: if enabled { "on" } else { "off" },
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Whether personalization is on (default on).
    pub async fn personalization_enabled(&self, principal: &str) -> Result<bool, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select enabled from core.personalization where principal_id = $1",
            &[&principal],
        )
        .await?
        .is_none_or(|r| r.get(0)))
    }

    /// The resolved profile. Empty when personalization is off. Every field carries its source records, and
    /// the records it displaced stay inspectable (`overridden`).
    pub async fn user_profile(
        &self,
        principal: &str,
        now: OffsetDateTime,
    ) -> Result<Vec<Field>, StoreError> {
        if !self.personalization_enabled(principal).await? {
            return Ok(Vec::new());
        }
        let rows: Vec<(Uuid, String)> = {
            let c = self.pool().get().await?;
            c.query(
                "select memory_id, attr_key from core.memory
                 where principal_id = $1 and mtype = 'user' and attr_key is not null and (expires_at is null or expires_at > $2)",
                &[&principal, &now],
            )
            .await?
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect()
        };
        let mut cands = Vec::new();
        for (id, key) in rows {
            if let Some(m) = self.get_memory(principal, id).await? {
                cands.push(Candidate {
                    key,
                    value: m.content,
                    source_kind: m.source_kind,
                    confirmed: m.confirmed,
                    classification: m.classification,
                    confidence: m.confidence,
                    updated_at: m.updated_at,
                    revision: m.revision,
                    id: id.to_string(),
                });
            }
        }
        Ok(profile::resolve(cands))
    }

    /// Live memories that name the same attribute in the same scope but disagree. Nothing is merged or
    /// overwritten: every claim keeps its source and version history, and the owner decides (REQ-LIFE-002).
    pub async fn memory_conflicts(
        &self,
        principal: &str,
        now: OffsetDateTime,
    ) -> Result<Vec<(String, String, Vec<jarvis_domain::profile::Candidate>)>, StoreError> {
        let rows: Vec<(Uuid, String, String)> = {
            let c = self.pool().get().await?;
            c.query(
                "select memory_id, scope, attr_key from core.memory
                 where principal_id = $1 and attr_key is not null and (expires_at is null or expires_at > $2)
                 order by scope, attr_key, created_at",
                &[&principal, &now],
            )
            .await?
            .iter()
            .map(|r| (r.get(0), r.get(1), r.get(2)))
            .collect()
        };
        let mut groups: std::collections::BTreeMap<(String, String), Vec<Candidate>> =
            std::collections::BTreeMap::new();
        for (id, scope, key) in rows {
            if let Some(m) = self.get_memory(principal, id).await? {
                groups
                    .entry((scope, key.clone()))
                    .or_default()
                    .push(Candidate {
                        key,
                        value: m.content,
                        source_kind: m.source_kind,
                        confirmed: m.confirmed,
                        classification: m.classification,
                        confidence: m.confidence,
                        updated_at: m.updated_at,
                        revision: m.revision,
                        id: id.to_string(),
                    });
            }
        }
        Ok(groups
            .into_iter()
            .filter(|(_, v)| {
                let mut seen: Vec<String> =
                    v.iter().map(|c| c.value.trim().to_lowercase()).collect();
                seen.sort();
                seen.dedup();
                seen.len() > 1
            })
            .map(|((scope, key), v)| (scope, key, v))
            .collect())
    }
}
