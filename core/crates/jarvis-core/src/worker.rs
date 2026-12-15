//! `WorkerService`: the only surface a worker process can reach (REQ-ARC-005, REQ-SEC-002).
//!
//! It is served on its own Unix socket. A worker therefore has no route to `ControlService`,
//! `CoreService.Execute`, policy, the event log or the key material. Every call needs the
//! `worker.execute` grant; every mutation is fenced by the attempt token.

use jarvis_contracts::v1::{
    AttemptOutcomeKind, ClaimTaskRequest, ClaimTaskResponse, EffectRequest, EffectResponse,
    HeartbeatRequest, HeartbeatResponse, ReportAttemptRequest, ReportAttemptResponse,
    worker_service_server::WorkerService,
};
use jarvis_store::{AttemptOutcome, EffectGate, StoreError};
use time::OffsetDateTime;
use tonic::{Request, Response, Status};
use tracing::error;
use uuid::Uuid;

use crate::service::Svc;

const ACTION: &str = "worker.execute";

fn ts(t: OffsetDateTime) -> prost_types::Timestamp {
    prost_types::Timestamp {
        seconds: t.unix_timestamp(),
        nanos: i32::try_from(t.nanosecond()).unwrap_or(0),
    }
}

fn map_err(e: &StoreError) -> Status {
    match e {
        StoreError::Rejected(d) => match d.class {
            jarvis_contracts::v1::ErrorClass::Conflict => Status::aborted(d.code),
            jarvis_contracts::v1::ErrorClass::InvalidArgument => Status::invalid_argument(d.code),
            _ => Status::failed_precondition(d.code),
        },
        other => {
            error!(error = %other, "worker call failed");
            Status::unavailable("storage unavailable")
        }
    }
}

fn ttl(seconds: u32) -> Result<time::Duration, Status> {
    if (1..=300).contains(&seconds) {
        Ok(time::Duration::seconds(i64::from(seconds)))
    } else {
        Err(Status::invalid_argument("lease_seconds must be 1..=300"))
    }
}

fn attempt(id: &str) -> Result<Uuid, Status> {
    Uuid::parse_str(id).map_err(|_| Status::invalid_argument("attempt_id"))
}

fn key(k: &str) -> Result<&str, Status> {
    if k.is_empty() || k.len() > 256 {
        Err(Status::invalid_argument("idempotency_key"))
    } else {
        Ok(k)
    }
}

impl Svc {
    async fn worker_gate<T>(
        &self,
        req: &Request<T>,
        principal: &str,
        audit: bool,
    ) -> Result<(), Status> {
        self.check_peer(req)?;
        let d = &self.0;
        if !d.status().accepts_work() {
            return Err(Status::unavailable("the Core is not accepting work"));
        }
        if principal.is_empty() || principal.len() > 128 {
            return Err(Status::invalid_argument("principal_id is required"));
        }
        let decision = d.store.authorize(principal, ACTION).await.map_err(|e| {
            error!(error = %e, "policy store unavailable; denying worker call");
            Status::unavailable("authorization could not be evaluated")
        })?;
        if audit {
            d.store
                .audit_decision(principal, ACTION, decision, d.clock.now())
                .await
                .map_err(|e| {
                    error!(error = %e, "audit unavailable; denying worker call");
                    Status::unavailable("the decision could not be audited")
                })?;
        }
        if decision.is_allowed() {
            Ok(())
        } else {
            d.inc("worker.denied");
            Err(Status::permission_denied(
                "the principal may not act as a worker",
            ))
        }
    }
}

#[tonic::async_trait]
impl WorkerService for Svc {
    async fn claim_task(
        &self,
        req: Request<ClaimTaskRequest>,
    ) -> Result<Response<ClaimTaskResponse>, Status> {
        self.worker_gate(&req, &req.get_ref().principal_id.clone(), true)
            .await?;
        let r = req.into_inner();
        if r.worker_id.is_empty() || r.worker_id.len() > 128 {
            return Err(Status::invalid_argument("worker_id"));
        }
        let lease = ttl(r.lease_seconds)?;
        let claim = self
            .0
            .claim_task(&r.worker_id, lease)
            .await
            .map_err(|e| match e {
                crate::daemon::ServeError::Store(s) => map_err(&s),
                other => {
                    error!(error = %other, "claim failed");
                    Status::unavailable("claim failed")
                }
            })?;
        Ok(Response::new(match claim {
            None => ClaimTaskResponse::default(),
            Some(c) => ClaimTaskResponse {
                has_task: true,
                task_id: c.task_id.to_string(),
                attempt_id: c.attempt_id.to_string(),
                fencing_token: c.fencing_token,
                kind: c.kind,
                params: c.params,
                lease_until: Some(ts(c.lease_until)),
                trace_id: c.trace_id,
            },
        }))
    }

    async fn heartbeat(
        &self,
        req: Request<HeartbeatRequest>,
    ) -> Result<Response<HeartbeatResponse>, Status> {
        self.worker_gate(&req, &req.get_ref().principal_id.clone(), false)
            .await?;
        let r = req.into_inner();
        let until = self
            .0
            .store
            .heartbeat(
                attempt(&r.attempt_id)?,
                r.fencing_token,
                ttl(r.lease_seconds)?,
                self.0.clock.now(),
            )
            .await
            .map_err(|e| map_err(&e))?;
        Ok(Response::new(HeartbeatResponse {
            lease_until: Some(ts(until)),
        }))
    }

    async fn begin_effect(
        &self,
        req: Request<EffectRequest>,
    ) -> Result<Response<EffectResponse>, Status> {
        self.worker_gate(&req, &req.get_ref().principal_id.clone(), false)
            .await?;
        let r = req.into_inner();
        // An isolated or suspended Core must not start new external effects.
        if !self.0.egress_allowed() {
            return Err(Status::unavailable(
                "external effects are not allowed right now",
            ));
        }
        let gate = self
            .0
            .store
            .begin_effect(
                attempt(&r.attempt_id)?,
                r.fencing_token,
                key(&r.idempotency_key)?,
                self.0.clock.now(),
            )
            .await
            .map_err(|e| map_err(&e))?;
        Ok(Response::new(EffectResponse {
            already_confirmed: gate == EffectGate::AlreadyConfirmed,
        }))
    }

    async fn confirm_effect(
        &self,
        req: Request<EffectRequest>,
    ) -> Result<Response<EffectResponse>, Status> {
        self.worker_gate(&req, &req.get_ref().principal_id.clone(), false)
            .await?;
        let r = req.into_inner();
        self.0
            .store
            .confirm_effect(
                attempt(&r.attempt_id)?,
                r.fencing_token,
                key(&r.idempotency_key)?,
                self.0.clock.now(),
            )
            .await
            .map_err(|e| map_err(&e))?;
        Ok(Response::new(EffectResponse {
            already_confirmed: true,
        }))
    }

    async fn report_attempt(
        &self,
        req: Request<ReportAttemptRequest>,
    ) -> Result<Response<ReportAttemptResponse>, Status> {
        self.worker_gate(&req, &req.get_ref().principal_id.clone(), false)
            .await?;
        let r = req.into_inner();
        let outcome = match AttemptOutcomeKind::try_from(r.outcome)
            .unwrap_or(AttemptOutcomeKind::Unspecified)
        {
            AttemptOutcomeKind::Succeeded => AttemptOutcome::Succeeded,
            AttemptOutcomeKind::PermanentFailure => AttemptOutcome::PermanentFailure,
            AttemptOutcomeKind::TransientFailure => AttemptOutcome::TransientFailure,
            AttemptOutcomeKind::Unspecified => return Err(Status::invalid_argument("outcome")),
        };
        let task_state = self
            .0
            .store
            .complete_attempt(
                attempt(&r.attempt_id)?,
                r.fencing_token,
                outcome,
                self.0.clock.now(),
            )
            .await
            .map_err(|e| map_err(&e))?;
        self.0.inc("worker.reported");
        Ok(Response::new(ReportAttemptResponse { task_state }))
    }
}
