//! Versioned capabilities: learned from verified runs, scanned, tested, measured and approved by the
//! owner before they can be active (REQ-CAP-001..004). Code is stored as data and never executed here.

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::DomainError;
use jarvis_domain::skill::{self, Block, CapState, Case};
use jarvis_domain::tool::sha256_hex;
use time::OffsetDateTime;
use tokio_postgres::Transaction;
use uuid::Uuid;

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

/// What a candidate is learned from.
#[derive(Debug, Clone)]
pub enum Source<'a> {
    /// A finished run.
    Run(Uuid),
    /// Owner feedback, by reference.
    Feedback(&'a str),
}

/// What is being proposed.
#[derive(Debug, Clone)]
pub struct Proposal<'a> {
    /// Capability name.
    pub name: &'a str,
    /// `procedure` or `tool`.
    pub kind: &'a str,
    /// What it does.
    pub summary: &'a str,
    /// What must hold before it can be used.
    pub prerequisites: &'a str,
    /// Where it does not apply.
    pub limits: &'a str,
    /// Permissions it needs.
    pub permissions: &'a [&'a str],
    /// Generated code (tools only).
    pub code: Option<&'a str>,
    /// `(dependency, minimum version)`.
    pub deps: &'a [(&'a str, i32)],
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
    name: &str,
    version: i32,
    action: &str,
    actor: &str,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    tx.execute("insert into core.capability_event (name, version, action, actor, at) values ($1,$2,$3,$4,$5)", &[&name, &version, &action, &actor, &now]).await?;
    append(
        tx,
        &AuditEvent {
            actor,
            action: &format!("capability.{action}"),
            subject: &format!("{name}@{version}"),
            outcome: "ok",
        },
        now,
    )
    .await?;
    Ok(())
}

async fn state_of(tx: &Transaction<'_>, name: &str, version: i32) -> Result<CapState, StoreError> {
    let r = tx
        .query_opt(
            "select state from core.capability where name = $1 and version = $2 for update",
            &[&name, &version],
        )
        .await?
        .ok_or_else(|| {
            reject(
                ErrorClass::InvalidArgument,
                "cap.unknown",
                "no such capability version",
            )
        })?;
    CapState::parse(&r.get::<_, String>(0)).ok_or(StoreError::Corrupt("capability state"))
}

impl Store {
    /// Proposes a new version learned from sources. Every run source must have SUCCEEDED (all of its
    /// tasks verified successful): a failed or unfinished run can never seed a capability. The result is
    /// PROPOSED and inert until reviewed.
    pub async fn cap_propose(
        &self,
        p: &Proposal<'_>,
        sources: &[Source<'_>],
        by: &str,
        now: OffsetDateTime,
    ) -> Result<i32, StoreError> {
        if sources.is_empty() {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "cap.no_provenance",
                "a capability needs at least one source run or feedback",
            ));
        }
        if !matches!(p.kind, "procedure" | "tool") || (p.kind == "tool") != p.code.is_some() {
            return Err(reject(
                ErrorClass::InvalidArgument,
                "cap.bad_kind",
                "tools carry code, procedures do not",
            ));
        }
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        for s in sources {
            if let Source::Run(run) = s {
                let st: Option<String> = tx
                    .query_opt("select state from execution.run where run_id = $1", &[run])
                    .await?
                    .map(|r| r.get(0));
                if st.as_deref() != Some("SUCCEEDED") {
                    append(
                        &tx,
                        &AuditEvent {
                            actor: by,
                            action: "capability.refused",
                            subject: p.name,
                            outcome: "source_not_succeeded",
                        },
                        now,
                    )
                    .await?;
                    tx.commit().await?;
                    return Err(reject(
                        ErrorClass::PermissionDenied,
                        "cap.source_not_verified",
                        "a run that did not succeed cannot become a capability",
                    ));
                }
            }
        }
        let version: i32 = tx
            .query_one(
                "select coalesce(max(version), 0) + 1 from core.capability where name = $1",
                &[&p.name],
            )
            .await?
            .get(0);
        let hash = p.code.map(|c| sha256_hex(c.as_bytes()));
        let ws = p.code.map(|_| format!("proposal:{}:{version}", p.name));
        let perms: Vec<&str> = p.permissions.to_vec();
        tx.execute(
            "insert into core.capability (name, version, kind, state, summary, prerequisites, limits, permissions, code, code_hash, workspace, created_by, created_at, updated_at)
             values ($1,$2,$3,'PROPOSED',$4,$5,$6,$7,$8,$9,$10,$11,$12,$12)",
            &[&p.name, &version, &p.kind, &p.summary, &p.prerequisites, &p.limits, &perms, &p.code, &hash, &ws, &by, &now],
        )
        .await
        .map_err(|_| reject(ErrorClass::InvalidArgument, "cap.bad_name", "invalid capability name"))?;
        for s in sources {
            let (k, r) = match s {
                Source::Run(id) => ("run", id.to_string()),
                Source::Feedback(f) => ("feedback", (*f).to_owned()),
            };
            tx.execute("insert into core.capability_source (name, version, kind, ref) values ($1,$2,$3,$4) on conflict do nothing", &[&p.name, &version, &k, &r]).await?;
        }
        for (d, m) in p.deps {
            tx.execute("insert into core.capability_dep (name, version, dep_name, min_version) values ($1,$2,$3,$4)", &[&p.name, &version, d, m]).await?;
        }
        log(&tx, p.name, version, "proposed", by, now).await?;
        tx.commit().await?;
        Ok(version)
    }

    /// Runs the static scan on the stored code and records the result. Findings block approval.
    pub async fn cap_scan(
        &self,
        name: &str,
        version: i32,
        now: OffsetDateTime,
    ) -> Result<Vec<String>, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let st = state_of(&tx, name, version).await?;
        if st != CapState::Proposed {
            return Err(reject(
                ErrorClass::Conflict,
                "cap.not_proposed",
                "only a proposed version can be scanned",
            ));
        }
        let code: Option<String> = tx
            .query_one(
                "select code from core.capability where name = $1 and version = $2",
                &[&name, &version],
            )
            .await?
            .get(0);
        let findings = code.as_deref().map(skill::scan_code).unwrap_or_default();
        let (ok, text) = (findings.is_empty(), findings.join(","));
        tx.execute("update core.capability set scan_ok = $3, scan_findings = $4, updated_at = $5 where name = $1 and version = $2", &[&name, &version, &ok, &text, &now]).await?;
        log(
            &tx,
            name,
            version,
            if ok { "scan_passed" } else { "scan_failed" },
            "core",
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(findings)
    }

    /// Records test evidence for a version.
    pub async fn cap_record_tests(
        &self,
        name: &str,
        version: i32,
        passed: i32,
        failed: i32,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        let n = c.execute("update core.capability set tests_passed = $3, tests_failed = $4, updated_at = $5 where name = $1 and version = $2 and state = 'PROPOSED'", &[&name, &version, &passed, &failed, &now]).await?;
        if n == 0 {
            return Err(reject(
                ErrorClass::Conflict,
                "cap.not_proposed",
                "only a proposed version takes test evidence",
            ));
        }
        Ok(())
    }

    /// Records one comparison case against the baseline.
    pub async fn cap_record_case(
        &self,
        name: &str,
        version: i32,
        case_id: &str,
        c: Case,
    ) -> Result<(), StoreError> {
        let db = self.pool().get().await?;
        db.execute(
            "insert into core.capability_case (name, version, case_id, baseline_ok, candidate_ok, security_ok) values ($1,$2,$3,$4,$5,$6)
             on conflict (name, version, case_id) do update set baseline_ok = excluded.baseline_ok, candidate_ok = excluded.candidate_ok, security_ok = excluded.security_ok",
            &[&name, &version, &case_id, &c.baseline_ok, &c.candidate_ok, &c.security_ok],
        )
        .await
        .map_err(|_| reject(ErrorClass::InvalidArgument, "cap.unknown", "no such capability version"))?;
        Ok(())
    }

    /// The owner approves a reviewed version: the scan must have passed (tools) and the tests must exist
    /// and all pass. The attestation binds name, version, code hash, permissions, dependencies and the
    /// approving device. It is a recorded owner approval, not an asymmetric signature.
    pub async fn cap_approve(
        &self,
        name: &str,
        version: i32,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<String, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        owner(&tx, by).await?;
        if state_of(&tx, name, version).await? != CapState::Proposed {
            return Err(reject(
                ErrorClass::Conflict,
                "cap.not_proposed",
                "only a proposed version can be approved",
            ));
        }
        let r = tx.query_one("select kind, scan_ok, tests_passed, tests_failed, code_hash, permissions from core.capability where name = $1 and version = $2", &[&name, &version]).await?;
        let (kind, scan, passed, failed): (String, Option<bool>, i32, i32) =
            (r.get(0), r.get(1), r.get(2), r.get(3));
        if kind == "tool" && scan != Some(true) {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "cap.scan_required",
                "generated code must pass the scan before approval",
            ));
        }
        if passed == 0 || failed > 0 {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "cap.tests_required",
                "approval needs test evidence with no failures",
            ));
        }
        let hash: Option<String> = r.get(4);
        let perms: Vec<String> = r.get(5);
        let deps: Vec<String> = tx.query("select dep_name || '>=' || min_version from core.capability_dep where name = $1 and version = $2 order by 1", &[&name, &version]).await?.iter().map(|x| x.get(0)).collect();
        let att = sha256_hex(
            format!(
                "{name}|{version}|{}|{}|{}|{by}",
                hash.unwrap_or_default(),
                perms.join(","),
                deps.join(",")
            )
            .as_bytes(),
        );
        tx.execute("update core.capability set state = 'APPROVED', attestation = $3, approved_by = $4, updated_at = $5 where name = $1 and version = $2", &[&name, &version, &att, &by, &now]).await?;
        log(&tx, name, version, "approved", by, now).await?;
        tx.commit().await?;
        Ok(att)
    }

    /// The owner promotes an approved version to ACTIVE. The comparison against the baseline must pass
    /// (no regression, no security failure), every dependency must have an active, non-revoked version
    /// at the required minimum, and the previously active version becomes the rollback target.
    pub async fn cap_activate(
        &self,
        name: &str,
        version: i32,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        owner(&tx, by).await?;
        if state_of(&tx, name, version).await? != CapState::Approved {
            return Err(reject(
                ErrorClass::PermissionDenied,
                "cap.not_approved",
                "only an approved version can be activated",
            ));
        }
        let cases: Vec<Case> = tx
            .query("select baseline_ok, candidate_ok, security_ok from core.capability_case where name = $1 and version = $2", &[&name, &version])
            .await?
            .iter()
            .map(|r| Case { baseline_ok: r.get(0), candidate_ok: r.get(1), security_ok: r.get(2) })
            .collect();
        if let Err(b) = skill::verdict(&cases) {
            append(
                &tx,
                &AuditEvent {
                    actor: by,
                    action: "capability.promotion_blocked",
                    subject: &format!("{name}@{version}"),
                    outcome: &format!("{b:?}"),
                },
                now,
            )
            .await?;
            tx.commit().await?;
            return Err(match b {
                Block::Security => reject(
                    ErrorClass::PermissionDenied,
                    "cap.security_failure",
                    "a security failure blocks promotion",
                ),
                Block::Regression => reject(
                    ErrorClass::PermissionDenied,
                    "cap.regression",
                    "a regression against the baseline blocks promotion",
                ),
                Block::TooFewCases => reject(
                    ErrorClass::PermissionDenied,
                    "cap.too_few_cases",
                    "too few comparison cases",
                ),
                Block::NoImprovement => reject(
                    ErrorClass::PermissionDenied,
                    "cap.no_improvement",
                    "the candidate is not better than the baseline",
                ),
            });
        }
        let deps = tx.query("select dep_name, min_version from core.capability_dep where name = $1 and version = $2", &[&name, &version]).await?;
        for d in &deps {
            let (dn, min): (String, i32) = (d.get(0), d.get(1));
            let ok = tx.query_opt("select 1 from core.capability where name = $1 and state = 'ACTIVE' and version >= $2", &[&dn, &min]).await?.is_some();
            if !ok {
                return Err(reject(
                    ErrorClass::Conflict,
                    "cap.dependency",
                    "a dependency is missing, incompatible or revoked",
                ));
            }
        }
        let prev: Option<i32> = tx.query_opt("select version from core.capability where name = $1 and state = 'ACTIVE' for update", &[&name]).await?.map(|r| r.get(0));
        if let Some(p) = prev {
            tx.execute("update core.capability set state = 'SUPERSEDED', updated_at = $3 where name = $1 and version = $2", &[&name, &p, &now]).await?;
        }
        tx.execute("update core.capability set state = 'ACTIVE', rollback_to = $3, updated_at = $4 where name = $1 and version = $2", &[&name, &version, &prev, &now]).await?;
        log(&tx, name, version, "activated", by, now).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The owner withdraws a version. Active versions that depend on it are revoked with it, so
    /// nothing keeps running on a revoked dependency.
    pub async fn cap_revoke(
        &self,
        name: &str,
        version: i32,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<u64, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        owner(&tx, by).await?;
        let st = state_of(&tx, name, version).await?;
        if matches!(st, CapState::Revoked | CapState::Rejected) {
            return Err(reject(
                ErrorClass::Conflict,
                "cap.finished",
                "already revoked or rejected",
            ));
        }
        tx.execute("update core.capability set state = 'REVOKED', updated_at = $3 where name = $1 and version = $2", &[&name, &version, &now]).await?;
        log(&tx, name, version, "revoked", by, now).await?;
        let mut n = 1;
        let mut work = vec![name.to_owned()];
        while let Some(dep) = work.pop() {
            let still_active = tx
                .query_opt(
                    "select 1 from core.capability where name = $1 and state = 'ACTIVE'",
                    &[&dep],
                )
                .await?
                .is_some();
            if still_active && dep != name {
                continue;
            }
            let users = tx
                .query(
                    "select c.name, c.version from core.capability c join core.capability_dep d on d.name = c.name and d.version = c.version
                     where d.dep_name = $1 and c.state = 'ACTIVE' for update of c",
                    &[&dep],
                )
                .await?;
            for u in &users {
                let (un, uv): (String, i32) = (u.get(0), u.get(1));
                tx.execute("update core.capability set state = 'REVOKED', updated_at = $3 where name = $1 and version = $2", &[&un, &uv, &now]).await?;
                log(&tx, &un, uv, "revoked_dependency", by, now).await?;
                n += 1;
                work.push(un);
            }
        }
        tx.commit().await?;
        Ok(n)
    }

    /// The owner returns to the rollback target of the active version.
    pub async fn cap_rollback(
        &self,
        name: &str,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<i32, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        owner(&tx, by).await?;
        let r = tx
            .query_opt("select version, rollback_to from core.capability where name = $1 and state = 'ACTIVE' for update", &[&name])
            .await?
            .ok_or_else(|| reject(ErrorClass::Conflict, "cap.not_active", "no active version"))?;
        let (cur, target): (i32, Option<i32>) = (r.get(0), r.get(1));
        let target = target.ok_or_else(|| {
            reject(
                ErrorClass::Conflict,
                "cap.no_rollback",
                "no earlier version to return to",
            )
        })?;
        let t = state_of(&tx, name, target).await?;
        if t != CapState::Superseded {
            return Err(reject(
                ErrorClass::Conflict,
                "cap.rollback_unavailable",
                "the rollback target is not available",
            ));
        }
        tx.execute("update core.capability set state = 'REVOKED', updated_at = $3 where name = $1 and version = $2", &[&name, &cur, &now]).await?;
        tx.execute("update core.capability set state = 'ACTIVE', updated_at = $3 where name = $1 and version = $2", &[&name, &target, &now]).await?;
        log(&tx, name, target, "rolled_back", by, now).await?;
        tx.commit().await?;
        Ok(target)
    }

    /// Code of the active version: the only code that may ever be handed to an executor.
    pub async fn cap_active_code(&self, name: &str) -> Result<Option<(i32, String)>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt("select version, code from core.capability where name = $1 and state = 'ACTIVE' and code is not null", &[&name]).await?.map(|r| (r.get(0), r.get(1))))
    }

    /// State of a version.
    pub async fn cap_state(
        &self,
        name: &str,
        version: i32,
    ) -> Result<Option<CapState>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select state from core.capability where name = $1 and version = $2",
            &[&name, &version],
        )
        .await?
        .and_then(|r| CapState::parse(&r.get::<_, String>(0))))
    }

    /// Provenance of a version as `(kind, ref)`.
    pub async fn cap_sources(
        &self,
        name: &str,
        version: i32,
    ) -> Result<Vec<(String, String)>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query("select kind, ref from core.capability_source where name = $1 and version = $2 order by kind, ref", &[&name, &version]).await?.iter().map(|r| (r.get(0), r.get(1))).collect())
    }
}
