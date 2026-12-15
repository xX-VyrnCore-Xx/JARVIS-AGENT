//! Trace export and queue metrics (REQ-OBS-001, REQ-OBS-002, REQ-OBS-003).
//!
//! Telemetry carries identifiers, states and counts only: never task parameters, command payloads,
//! idempotency keys (a short digest is used) or any secret.

use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Store, StoreError};

/// One span-like event of a run, in causal order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceEvent {
    /// Global order.
    pub seq: i64,
    /// When it happened.
    pub at: OffsetDateTime,
    /// `core` or `worker:<id>`.
    pub component: String,
    /// Event name, e.g. `task.claimed`.
    pub name: String,
    /// Identifier or short digest; never content.
    pub subject: String,
}

/// Queue and health gauges; `None` means "no sample", which a dashboard must show as unknown.
#[derive(Debug, Clone, PartialEq)]
pub struct QueueMetrics {
    /// Tasks waiting for dispatch (READY or RETRY_WAIT).
    pub ready: Option<i64>,
    /// Tasks leased or running.
    pub in_flight: Option<i64>,
    /// Tasks FAILED.
    pub failed: Option<i64>,
    /// Tasks awaiting effect reconciliation.
    pub unknown_effect: Option<i64>,
    /// Age in seconds of the oldest dispatchable task; `None` when the queue is empty.
    pub oldest_ready_age_seconds: Option<f64>,
    /// Open alerts.
    pub open_alerts: Option<i64>,
    /// Incidents not closed.
    pub open_incidents: Option<i64>,
}

impl QueueMetrics {
    /// Every gauge unknown (storage unreachable).
    #[must_use]
    pub const fn unknown() -> Self {
        Self {
            ready: None,
            in_flight: None,
            failed: None,
            unknown_effect: None,
            oldest_ready_age_seconds: None,
            open_alerts: None,
            open_incidents: None,
        }
    }
}

impl Store {
    /// Trace id of a run.
    pub async fn run_trace_id(&self, run_id: Uuid) -> Result<Option<String>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query_opt(
            "select trace_id from execution.run where run_id = $1",
            &[&run_id],
        )
        .await?
        .map(|r| r.get(0)))
    }

    /// All events of a trace in order (the exportable view).
    pub async fn trace(&self, trace_id: &str) -> Result<Vec<TraceEvent>, StoreError> {
        let c = self.pool().get().await?;
        Ok(c.query(
            "select seq, at, component, name, subject from execution.trace_event
             where trace_id = $1 order by seq",
            &[&trace_id],
        )
        .await?
        .iter()
        .map(|r| TraceEvent {
            seq: r.get(0),
            at: r.get(1),
            component: r.get(2),
            name: r.get(3),
            subject: r.get(4),
        })
        .collect())
    }

    /// Trace as JSON lines (`trace_id`, `seq`, `component`, `name`, `subject`, `time_unix_nano`).
    pub async fn export_trace(&self, trace_id: &str) -> Result<String, StoreError> {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let mut out = String::new();
        for e in self.trace(trace_id).await? {
            let at = e.at.unix_timestamp_nanos();
            out.push_str(&format!(
                "{{\"trace_id\":\"{}\",\"seq\":{},\"time_unix_nano\":{},\"component\":\"{}\",\"name\":\"{}\",\"subject\":\"{}\"}}\n",
                esc(trace_id),
                e.seq,
                at,
                esc(&e.component),
                esc(&e.name),
                esc(&e.subject)
            ));
        }
        Ok(out)
    }

    /// Reads real gauges. An empty queue has no oldest age (`None`), not zero.
    pub async fn queue_metrics(&self, now: OffsetDateTime) -> Result<QueueMetrics, StoreError> {
        let c = self.pool().get().await?;
        let r = c
            .query_one(
                "select
                   count(*) filter (where state in ('READY','RETRY_WAIT')),
                   count(*) filter (where state in ('LEASED','RUNNING')),
                   count(*) filter (where state = 'FAILED'),
                   count(*) filter (where state = 'UNKNOWN_EFFECT'),
                   extract(epoch from ($1::timestamptz - min(created_at) filter (where state in ('READY','RETRY_WAIT'))))::float8
                 from execution.task",
                &[&now],
            )
            .await?;
        let a = c
            .query_one(
                "select (select count(*) from security.alert where state = 'OPEN'),
                        (select count(*) from security.incident where state <> 'CLOSED')",
                &[],
            )
            .await?;
        Ok(QueueMetrics {
            ready: Some(r.get(0)),
            in_flight: Some(r.get(1)),
            failed: Some(r.get(2)),
            unknown_effect: Some(r.get(3)),
            oldest_ready_age_seconds: r.get::<_, Option<f64>>(4).map(|v| v.max(0.0)),
            open_alerts: Some(a.get(0)),
            open_incidents: Some(a.get(1)),
        })
    }
}
