//! Extension lifecycle (REQ-EXT-001, REQ-EXT-002, REQ-EXT-004): stage and verify, test, owner-approved
//! activation with explicit permission grants, quarantine and rollback.

use std::collections::HashMap;

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::DomainError;
use jarvis_domain::extension::{
    Manifest, ManifestError, PLATFORM_API, Semver, creates_cycle, new_permissions,
};
use time::OffsetDateTime;
use tokio_postgres::Transaction;

use crate::audit::{AuditEvent, append};
use crate::{Store, StoreError};

fn reject(class: ErrorClass, code: &'static str, message: &'static str) -> StoreError {
    StoreError::Rejected(DomainError {
        class,
        code,
        message,
        retryable: false,
    })
}

/// What activation did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Activation {
    /// Now the active version.
    Active,
    /// Asks for permissions the owner has not granted: stays pending, the active version is untouched.
    Pending(Vec<String>),
}

async fn owner(tx: &Transaction<'_>, who: &str) -> Result<(), StoreError> {
    let ok = tx.query_opt("select 1 from security.principal where principal_id = $1 and kind = 'owner_device' and revoked_at is null", &[&who]).await?.is_some();
    if ok {
        Ok(())
    } else {
        Err(reject(
            ErrorClass::PermissionDenied,
            "owner.only",
            "only the owner can do that",
        ))
    }
}

async fn log(
    tx: &Transaction<'_>,
    who: &str,
    action: &str,
    ext: &str,
    version: &str,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    append(
        tx,
        &AuditEvent {
            actor: who,
            action: &format!("extension.{action}"),
            subject: &format!("{ext}@{version}"),
            outcome: "ok",
        },
        now,
    )
    .await?;
    Ok(())
}

impl Store {
    /// Stages a version: the manifest is validated, the artifact must match its hash, the API range must
    /// include this platform, dependencies must be active at the required version and must not form a
    /// cycle. Nothing runs and no permission is granted.
    pub async fn ext_stage(
        &self,
        m: &Manifest,
        artifact: &[u8],
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        m.validate().map_err(|e| match e {
            ManifestError::Incompatible => reject(
                ErrorClass::InvalidArgument,
                "ext.incompatible",
                "the extension does not support this platform API",
            ),
            _ => reject(
                ErrorClass::InvalidArgument,
                "ext.manifest_invalid",
                "the manifest is invalid",
            ),
        })?;
        m.verify_artifact(artifact).map_err(|_| {
            reject(
                ErrorClass::PermissionDenied,
                "ext.tampered",
                "the artifact does not match its declared hash",
            )
        })?;
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let mut edges: HashMap<String, Vec<String>> = HashMap::new();
        for r in tx.query("select d.ext_id, d.dep_id from core.extension_dep d join core.extension_version v on v.ext_id = d.ext_id and v.version = d.version where v.state = 'ACTIVE'", &[]).await? {
            edges.entry(r.get(0)).or_default().push(r.get(1));
        }
        let dep_ids: Vec<String> = m.deps.iter().map(|d| d.0.clone()).collect();
        if creates_cycle(&m.id, &dep_ids, &edges) {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "ext.cycle",
                "the dependencies form a cycle",
            ));
        }
        for (dep, min) in &m.deps {
            let active: Option<String> = tx.query_opt("select version from core.extension_version where ext_id = $1 and state = 'ACTIVE'", &[dep]).await?.map(|r| r.get(0));
            let ok = active
                .as_deref()
                .and_then(Semver::parse)
                .zip(Semver::parse(min))
                .is_some_and(|(a, b)| a >= b);
            if !ok {
                return Err(reject(
                    ErrorClass::Conflict,
                    "ext.dependency",
                    "a dependency is missing, too old or not active",
                ));
            }
        }
        if let Some(latest) = tx.query_opt("select version from core.extension_version where ext_id = $1 order by created_at desc limit 1", &[&m.id]).await? {
            let cur: String = latest.get(0);
            if Semver::parse(&m.version) <= Semver::parse(&cur) {
                return Err(reject(ErrorClass::Conflict, "ext.version_not_newer", "a staged version must be newer than the latest known one"));
            }
        }
        let (mem, cpu) = (
            i32::try_from(m.limits.memory_mb).unwrap_or(i32::MAX),
            i32::try_from(m.limits.cpu_ms).unwrap_or(i32::MAX),
        );
        let (lo, hi) = (
            i32::try_from(m.api_min).unwrap_or(i32::MAX),
            i32::try_from(m.api_max).unwrap_or(i32::MAX),
        );
        tx.execute(
            "insert into core.extension_version (ext_id, version, state, api_min, api_max, artifact_hash, artifact, permissions, memory_mb, cpu_ms, network, entrypoint, rollback_safe, created_at, updated_at)
             values ($1,$2,'STAGED',$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$13)",
            &[&m.id, &m.version, &lo, &hi, &m.artifact_hash, &artifact, &m.permissions, &mem, &cpu, &m.limits.network, &m.entrypoint, &m.rollback_safe, &now],
        )
        .await?;
        for (d, v) in &m.deps {
            tx.execute("insert into core.extension_dep (ext_id, version, dep_id, min_version) values ($1,$2,$3,$4)", &[&m.id, &m.version, d, v]).await?;
        }
        log(&tx, by, "staged", &m.id, &m.version, now).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Records the result of the isolated test run of a staged version.
    pub async fn ext_record_test(
        &self,
        ext: &str,
        version: &str,
        ok: bool,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        let state = if ok { "TESTED" } else { "REJECTED" };
        let n = c.execute("update core.extension_version set test_ok = $3, state = $4, updated_at = $5 where ext_id = $1 and version = $2 and state = 'STAGED'", &[&ext, &version, &ok, &state, &now]).await?;
        if n == 0 {
            return Err(reject(
                ErrorClass::Conflict,
                "ext.not_staged",
                "only a staged version takes a test result",
            ));
        }
        Ok(())
    }

    /// The owner activates a tested version and names the permissions they grant. For a first install every
    /// requested permission must be granted. For an upgrade, permissions the previous version did not
    /// have must be granted explicitly; otherwise the version stays PENDING and nothing changes.
    pub async fn ext_activate(
        &self,
        ext: &str,
        version: &str,
        grant: &[&str],
        by: &str,
        now: OffsetDateTime,
    ) -> Result<Activation, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        owner(&tx, by).await?;
        let r = tx
            .query_opt("select state, permissions, artifact, artifact_hash, rollback_safe from core.extension_version where ext_id = $1 and version = $2 for update", &[&ext, &version])
            .await?
            .ok_or_else(|| reject(ErrorClass::InvalidArgument, "ext.unknown", "no such extension version"))?;
        let (state, perms, art, hash): (String, Vec<String>, Vec<u8>, String) =
            (r.get(0), r.get(1), r.get(2), r.get(3));
        if state != "TESTED" && state != "PENDING" {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "ext.not_tested",
                "only a tested version can be activated",
            ));
        }
        if jarvis_domain::tool::sha256_hex(&art) != hash {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "ext.tampered",
                "the stored artifact no longer matches its hash",
            ));
        }
        let prev = tx.query_opt("select version, granted from core.extension_version where ext_id = $1 and state = 'ACTIVE' for update", &[&ext]).await?;
        let prev_granted: Vec<String> = prev.as_ref().map(|p| p.get(1)).unwrap_or_default();
        let missing: Vec<String> = new_permissions(&perms, &prev_granted)
            .into_iter()
            .filter(|p| !grant.contains(p))
            .map(str::to_owned)
            .collect();
        if !missing.is_empty() {
            tx.execute("update core.extension_version set state = 'PENDING', updated_at = $3 where ext_id = $1 and version = $2", &[&ext, &version, &now]).await?;
            log(&tx, by, "pending_permissions", ext, version, now).await?;
            tx.commit().await?;
            return Ok(Activation::Pending(missing));
        }
        let granted: Vec<String> = perms
            .iter()
            .filter(|p| prev_granted.contains(p) || grant.contains(&p.as_str()))
            .cloned()
            .collect();
        let prior: Option<String> = prev.as_ref().map(|p| p.get(0));
        if let Some(p) = &prior {
            tx.execute("update core.extension_version set state = 'SUPERSEDED', updated_at = $3 where ext_id = $1 and version = $2", &[&ext, p, &now]).await?;
        }
        tx.execute(
            "update core.extension_version set state = 'ACTIVE', granted = $3, prior_version = $4, approved_by = $5, updated_at = $6 where ext_id = $1 and version = $2",
            &[&ext, &version, &granted, &prior, &by, &now],
        )
        .await?;
        log(&tx, by, "activated", ext, version, now).await?;
        tx.commit().await?;
        Ok(Activation::Active)
    }

    /// An update failed: the version is quarantined, the extension's work is cancelled (its leases end,
    /// in-flight effects become unknown) and the previous verified version is restored if the failed one
    /// declared its data rollback-safe. Otherwise nothing is restored and the owner must decide.
    /// Returns the restored version, if any.
    pub async fn ext_fail_update(
        &self,
        ext: &str,
        version: &str,
        reason: &str,
        now: OffsetDateTime,
    ) -> Result<Option<String>, StoreError> {
        let restored = {
            let mut c = self.pool().get().await?;
            let tx = c.transaction().await?;
            let r = tx
                .query_opt("select state, prior_version, rollback_safe from core.extension_version where ext_id = $1 and version = $2 for update", &[&ext, &version])
                .await?
                .ok_or_else(|| reject(ErrorClass::InvalidArgument, "ext.unknown", "no such extension version"))?;
            let (state, prior, safe): (String, Option<String>, bool) =
                (r.get(0), r.get(1), r.get(2));
            if !matches!(state.as_str(), "ACTIVE" | "PENDING" | "TESTED" | "STAGED") {
                return Err(reject(
                    ErrorClass::Conflict,
                    "ext.not_failable",
                    "that version is not live or staged",
                ));
            }
            let (clean, _) = jarvis_domain::tool::redact(reason);
            tx.execute("update core.extension_version set state = 'QUARANTINED', reason = $3, updated_at = $4 where ext_id = $1 and version = $2", &[&ext, &version, &clean, &now]).await?;
            log(&tx, "core", "quarantined", ext, version, now).await?;
            let mut restored = None;
            if let (true, Some(p)) = (state == "ACTIVE" && safe, prior) {
                {
                    let n = tx.execute("update core.extension_version set state = 'ACTIVE', updated_at = $3 where ext_id = $1 and version = $2 and state = 'SUPERSEDED'", &[&ext, &p, &now]).await?;
                    if n == 1 {
                        log(&tx, "core", "restored", ext, &p, now).await?;
                        restored = Some(p);
                    }
                }
            }
            tx.commit().await?;
            restored
        };
        // Revoke leases: cancel every live run owned by the extension's principal.
        let runs: Vec<uuid::Uuid> = {
            let c = self.pool().get().await?;
            c.query(
                "select run_id from execution.run where principal_id = $1 and state = 'ACTIVE'",
                &[&format!("ext:{ext}")],
            )
            .await?
            .iter()
            .map(|r| r.get(0))
            .collect()
        };
        for run in runs {
            self.cancel_run(run, now).await?;
        }
        Ok(restored)
    }

    /// The active version of an extension and the permissions granted to it.
    pub async fn ext_active(&self, ext: &str) -> Result<Option<(String, Vec<String>)>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt("select version, granted from core.extension_version where ext_id = $1 and state = 'ACTIVE'", &[&ext]).await?.map(|r| (r.get(0), r.get(1))))
    }

    /// State of a version.
    pub async fn ext_state(&self, ext: &str, version: &str) -> Result<Option<String>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select state from core.extension_version where ext_id = $1 and version = $2",
            &[&ext, &version],
        )
        .await?
        .map(|r| r.get(0)))
    }

    /// Platform API level this Core implements.
    #[must_use]
    pub const fn ext_platform_api() -> u32 {
        PLATFORM_API
    }
}
