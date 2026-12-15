use std::sync::Arc;

use jarvis_contracts::v1::{
    CommandEnvelope, CommandResult, DependencyHealth, DependencyState, Error, ErrorClass,
    LiveRequest, LiveResponse, ReadyRequest, ReadyResponse, RuntimePhase, SubscribeRequest,
    command_result::Outcome, core_service_server::CoreService, event_service_server::EventService,
    health_service_server::HealthService,
};
use jarvis_domain::{DomainError, validate_command};
use jarvis_store::{CommandOutcome, StoreError};
use tonic::transport::server::UdsConnectInfo;
use tonic::{Request, Response, Status};
use tracing::{error, warn};

use crate::Daemon;
use crate::stream::subscribe;

#[derive(Clone)]
pub(crate) struct Svc(Arc<Daemon>);

impl Svc {
    pub(crate) fn new(d: Arc<Daemon>) -> Self {
        Self(d)
    }

    /// Authenticates the local peer by Unix credentials: only the owner's uid may talk to the Core.
    fn check_peer<T>(&self, req: &Request<T>) -> Result<(), Status> {
        let uid = req
            .extensions()
            .get::<UdsConnectInfo>()
            .and_then(|i| i.peer_cred)
            .map(|c| c.uid());
        match (uid, self.0.expected_peer_uid()) {
            (Some(got), Some(want)) if got == want => Ok(()),
            _ => Err(Status::unauthenticated(
                "peer is not the authenticated owner",
            )),
        }
    }
}

fn failure(
    id: &str,
    class: ErrorClass,
    code: &str,
    message: &str,
    retryable: bool,
) -> CommandResult {
    CommandResult {
        command_id: id.to_owned(),
        new_revision: 0,
        outcome: Some(Outcome::Error(Error {
            error_class: class as i32,
            code: code.to_owned(),
            message: message.to_owned(),
            retryable,
        })),
    }
}

fn from_domain(id: &str, e: &DomainError) -> CommandResult {
    failure(id, e.class, e.code, e.message, e.retryable)
}

/// Caps and escapes untrusted identifiers before logging (prevents log forging).
fn loggable(s: &str) -> String {
    s.chars().take(64).collect::<String>()
}

#[tonic::async_trait]
impl CoreService for Svc {
    async fn execute(
        &self,
        req: Request<CommandEnvelope>,
    ) -> Result<Response<CommandResult>, Status> {
        self.check_peer(&req)?;
        let cmd = req.into_inner();
        let d = &self.0;
        let id = cmd.command_id.as_str();

        if !d.status().accepts_work() {
            return Ok(Response::new(failure(
                id,
                ErrorClass::Unavailable,
                "runtime.not_ready",
                "the Core is not accepting work",
                true,
            )));
        }
        if let Err(e) = validate_command(&cmd, d.clock.as_ref()) {
            return Ok(Response::new(from_domain(id, &e)));
        }
        // Default deny, fail closed: any error obtaining or recording the decision is a denial.
        let decision = match d
            .store
            .authorize(&cmd.principal_id, &cmd.command_type)
            .await
        {
            Ok(x) => x,
            Err(e) => {
                error!(error = %e, "policy store unavailable; denying");
                return Ok(Response::new(failure(
                    id,
                    ErrorClass::Unavailable,
                    "policy.unavailable",
                    "authorization could not be evaluated; request denied",
                    true,
                )));
            }
        };
        // Every decision, allow or deny, is audited before it takes effect (REQ-SEC-003).
        let audited = d
            .store
            .audit_decision(
                &cmd.principal_id,
                &cmd.command_type,
                decision,
                d.clock.now(),
            )
            .await;
        if let Err(e) = audited {
            error!(error = %e, "audit unavailable; denying");
            return Ok(Response::new(failure(
                id,
                ErrorClass::Unavailable,
                "audit.unavailable",
                "the decision could not be audited; request denied",
                true,
            )));
        }
        if !decision.is_allowed() {
            warn!(principal = ?loggable(&cmd.principal_id), action = ?loggable(&cmd.command_type), ?decision, "denied");
            return Ok(Response::new(failure(
                id,
                ErrorClass::PermissionDenied,
                "policy.denied",
                "the principal is not permitted to perform this action",
                false,
            )));
        }
        let result = match d.store.execute(&cmd, d.clock.as_ref()).await {
            Ok(done) => match done.outcome {
                CommandOutcome::Applied { revision } => {
                    d.events.notify_waiters();
                    CommandResult {
                        command_id: cmd.command_id.clone(),
                        new_revision: revision,
                        outcome: Some(Outcome::Payload(Vec::new())),
                    }
                }
                CommandOutcome::Rejected {
                    class,
                    code,
                    revision,
                } => CommandResult {
                    command_id: cmd.command_id.clone(),
                    new_revision: revision,
                    outcome: Some(Outcome::Error(Error {
                        error_class: class as i32,
                        code,
                        message: "the command was refused".to_owned(),
                        retryable: false,
                    })),
                },
            },
            Err(StoreError::Rejected(e)) => from_domain(id, &e),
            Err(e) => {
                error!(error = %e, "storage failure");
                failure(
                    id,
                    ErrorClass::Unavailable,
                    "storage.unavailable",
                    "storage is unavailable",
                    true,
                )
            }
        };
        Ok(Response::new(result))
    }
}

#[tonic::async_trait]
impl HealthService for Svc {
    async fn live(&self, req: Request<LiveRequest>) -> Result<Response<LiveResponse>, Status> {
        self.check_peer(&req)?;
        Ok(Response::new(LiveResponse {
            phase: self.0.status().phase as i32,
        }))
    }

    async fn ready(&self, req: Request<ReadyRequest>) -> Result<Response<ReadyResponse>, Status> {
        self.check_peer(&req)?;
        let s = self.0.status();
        let db = if self.0.store.ping().await.is_ok() {
            DependencyState::Healthy
        } else {
            DependencyState::Failed
        };
        Ok(Response::new(ReadyResponse {
            ready: s.phase == RuntimePhase::Ready && db == DependencyState::Healthy,
            phase: s.phase as i32,
            connectivity: s.connectivity as i32,
            workload: s.workload as i32,
            dependencies: vec![DependencyHealth {
                name: "postgresql".to_owned(),
                state: db as i32,
            }],
        }))
    }
}

#[tonic::async_trait]
impl EventService for Svc {
    type SubscribeStream = crate::stream::EventStream;

    async fn subscribe(
        &self,
        req: Request<SubscribeRequest>,
    ) -> Result<Response<Self::SubscribeStream>, Status> {
        self.check_peer(&req)?;
        let SubscribeRequest {
            principal_id,
            after_cursor,
        } = req.into_inner();
        subscribe(self.0.clone(), principal_id, after_cursor)
            .await
            .map(Response::new)
    }
}
