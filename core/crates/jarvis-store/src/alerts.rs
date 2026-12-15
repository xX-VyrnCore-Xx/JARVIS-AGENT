//! Deduplicated alerts and the incident queue (REQ-OBS-004, REQ-INC-001, REQ-INC-002, REQ-INC-004).
//!
//! Everything here is deterministic SQL: raising an alert or opening an incident never calls a model.

use jarvis_contracts::v1::ErrorClass;
use jarvis_domain::DomainError;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::audit::{AuditEvent, append};
use crate::{Store, StoreError};

/// Alert severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// Informational.
    Info,
    /// Needs attention.
    Warning,
    /// Opens an incident.
    Critical,
}

impl Severity {
    fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }
}

/// What `raise_alert` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertKind {
    /// First occurrence: notify the owner.
    New,
    /// Same open alert inside the cooldown: counted, not notified.
    Duplicate,
    /// Same open alert after the cooldown: counted and notify again.
    Renotify,
}

/// Result of raising an alert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertOutcome {
    /// The (possibly existing) alert.
    pub alert_id: Uuid,
    /// New / duplicate / renotify.
    pub kind: AlertKind,
    /// Occurrences so far.
    pub occurrences: i64,
    /// Incident opened by this call (critical alerts only, first occurrence).
    pub incident: Option<Uuid>,
}

/// Incident row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incident {
    /// Incident id.
    pub incident_id: Uuid,
    /// Originating alert.
    pub alert_id: Uuid,
    /// `OPEN`, `CONTAINED` or `CLOSED`.
    pub state: String,
    /// Severity.
    pub severity: String,
}

/// Owner-supplied closure record (REQ-INC-004).
#[derive(Debug, Clone)]
pub struct Closure<'a> {
    /// Root cause.
    pub root_cause: &'a str,
    /// Residual risk.
    pub residual_risk: &'a str,
    /// Evidence of remediation (e.g. the corrective test id and result).
    pub remediation_evidence: &'a str,
    /// Owner principal signing off.
    pub signed_off_by: &'a str,
}

fn reject(code: &'static str, message: &'static str) -> StoreError {
    StoreError::Rejected(DomainError {
        class: ErrorClass::Conflict,
        code,
        message,
        retryable: false,
    })
}

fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect()
}

impl Store {
    /// Raises an alert, deduplicated by `dedup_key` while it is open. Critical alerts open an
    /// incident the first time. Summaries are truncated and stripped of control characters; callers
    /// must pass redacted text (identifiers and counts, never payloads).
    pub async fn raise_alert(
        &self,
        kind: &str,
        severity: Severity,
        dedup_key: &str,
        summary: &str,
        cooldown: Duration,
        now: OffsetDateTime,
    ) -> Result<AlertOutcome, StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        tx.execute("select pg_advisory_xact_lock(hashtext($1))", &[&dedup_key])
            .await?;
        let existing = tx
            .query_opt(
                "select alert_id, last_notified, occurrences from security.alert
                 where dedup_key = $1 and state = 'OPEN' for update",
                &[&dedup_key],
            )
            .await?;
        let out = if let Some(r) = existing {
            let (id, last, n): (Uuid, OffsetDateTime, i64) = (r.get(0), r.get(1), r.get(2));
            let renotify = now - last >= cooldown;
            tx.execute(
                "update security.alert set last_seen = $2, occurrences = occurrences + 1,
                        last_notified = case when $3 then $2 else last_notified end where alert_id = $1",
                &[&id, &now, &renotify],
            )
            .await?;
            AlertOutcome {
                alert_id: id,
                kind: if renotify {
                    AlertKind::Renotify
                } else {
                    AlertKind::Duplicate
                },
                occurrences: n + 1,
                incident: None,
            }
        } else {
            let id = Uuid::new_v4();
            tx.execute(
                "insert into security.alert (alert_id, dedup_key, kind, severity, summary, first_seen,
                                             last_seen, last_notified, state)
                 values ($1, $2, $3, $4, $5, $6, $6, $6, 'OPEN')",
                &[&id, &dedup_key, &clean(kind, 80), &severity.as_str(), &clean(summary, 300), &now],
            )
            .await?;
            let incident = if severity == Severity::Critical {
                let inc = Uuid::new_v4();
                tx.execute(
                    "insert into security.incident (incident_id, alert_id, severity, state, opened_at)
                     values ($1, $2, 'critical', 'OPEN', $3)",
                    &[&inc, &id, &now],
                )
                .await?;
                tx.execute(
                    "insert into security.incident_event (incident_id, at, kind, detail)
                     values ($1, $2, 'opened', $3)",
                    &[&inc, &now, &clean(summary, 300)],
                )
                .await?;
                Some(inc)
            } else {
                None
            };
            append(
                &tx,
                &AuditEvent {
                    actor: "core",
                    action: "alert.raised",
                    subject: &clean(kind, 80),
                    outcome: severity.as_str(),
                },
                now,
            )
            .await?;
            AlertOutcome {
                alert_id: id,
                kind: AlertKind::New,
                occurrences: 1,
                incident,
            }
        };
        tx.commit().await?;
        Ok(out)
    }

    /// Incidents that are not closed, oldest first.
    pub async fn incident_queue(&self) -> Result<Vec<Incident>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query(
            "select incident_id, alert_id, state, severity from security.incident
             where state <> 'CLOSED' order by opened_at, incident_id",
            &[],
        )
        .await?
        .iter()
        .map(|r| Incident {
            incident_id: r.get(0),
            alert_id: r.get(1),
            state: r.get(2),
            severity: r.get(3),
        })
        .collect())
    }

    /// Incident timeline, in order: `(kind, detail)`.
    pub async fn incident_timeline(
        &self,
        incident: Uuid,
    ) -> Result<Vec<(String, String)>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query(
            "select kind, detail from security.incident_event where incident_id = $1 order by seq",
            &[&incident],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect())
    }

    /// Adds a timeline entry.
    pub async fn incident_note(
        &self,
        incident: Uuid,
        kind: &str,
        detail: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let c = self.pool().get().await?;
        c.execute(
            "insert into security.incident_event (incident_id, at, kind, detail) values ($1, $2, $3, $4)",
            &[&incident, &now, &clean(kind, 80), &clean(detail, 300)],
        )
        .await?;
        Ok(())
    }

    /// Marks an OPEN incident CONTAINED, recording what was done.
    pub async fn mark_contained(
        &self,
        incident: Uuid,
        actions: &str,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut c = self.pool().get().await?;
        let tx = c.transaction().await?;
        let n = tx
            .execute("update security.incident set state = 'CONTAINED' where incident_id = $1 and state = 'OPEN'", &[&incident])
            .await?;
        if n != 1 {
            return Err(reject("incident.not_open", "the incident is not open"));
        }
        tx.execute(
            "insert into security.incident_event (incident_id, at, kind, detail) values ($1, $2, 'contained', $3)",
            &[&incident, &now, &clean(actions, 300)],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: "core",
                action: "incident.contained",
                subject: &incident.to_string(),
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Closes a CONTAINED incident. Requires root cause, residual risk, remediation evidence and
    /// sign-off by an active owner device; resolves the alert so it can fire again later.
    pub async fn close_incident(
        &self,
        incident: Uuid,
        c: &Closure<'_>,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let blank = |s: &str| s.trim().is_empty();
        if blank(c.root_cause) || blank(c.residual_risk) || blank(c.remediation_evidence) {
            return Err(reject(
                "incident.closure_incomplete",
                "root cause, residual risk and remediation evidence are required",
            ));
        }
        let mut conn = self.pool().get().await?;
        let tx = conn.transaction().await?;
        let owner = tx
            .query_opt(
                "select 1 from security.principal where principal_id = $1 and kind = 'owner_device' and revoked_at is null",
                &[&c.signed_off_by],
            )
            .await?;
        if owner.is_none() {
            return Err(reject(
                "incident.signoff_invalid",
                "closure must be signed off by an active owner device",
            ));
        }
        let n = tx
            .execute(
                "update security.incident set state = 'CLOSED', closed_at = $2, root_cause = $3, residual_risk = $4,
                        remediation_evidence = $5, signed_off_by = $6
                 where incident_id = $1 and state = 'CONTAINED'",
                &[&incident, &now, &clean(c.root_cause, 2000), &clean(c.residual_risk, 2000), &clean(c.remediation_evidence, 2000), &c.signed_off_by],
            )
            .await?;
        if n != 1 {
            return Err(reject(
                "incident.not_contained",
                "only a contained incident can be closed",
            ));
        }
        tx.execute(
            "update security.alert set state = 'RESOLVED' where alert_id = (select alert_id from security.incident where incident_id = $1)",
            &[&incident],
        )
        .await?;
        tx.execute(
            "insert into security.incident_event (incident_id, at, kind, detail) values ($1, $2, 'closed', $3)",
            &[&incident, &now, &clean(c.signed_off_by, 128)],
        )
        .await?;
        append(
            &tx,
            &AuditEvent {
                actor: c.signed_off_by,
                action: "incident.closed",
                subject: &incident.to_string(),
                outcome: "ok",
            },
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
