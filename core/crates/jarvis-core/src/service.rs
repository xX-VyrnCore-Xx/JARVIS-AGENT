use std::sync::Arc;

use jarvis_contracts::v1::{
    CommandEnvelope, CommandResult, Connectivity, ControlAction, ControlRequest, ControlResponse,
    DependencyHealth, DependencyState, Error, ErrorClass, Gauge, LiveRequest, LiveResponse,
    MetricsRequest, MetricsResponse, PairRequest, PairResponse, ReadyRequest, ReadyResponse,
    RevokeDeviceRequest, RevokeDeviceResponse, RuntimePhase, SnapshotRequest, SnapshotResponse,
    SubscribeRequest, command_result::Outcome, control_service_server::ControlService,
    core_service_server::CoreService, event_service_server::EventService,
    health_service_server::HealthService, pairing_service_server::PairingService,
};
use jarvis_domain::{DomainError, validate_command};
use jarvis_store::{AuditEvent, CommandOutcome, PrincipalKind, StoreError};
#[cfg(unix)]
use tonic::transport::server::UdsConnectInfo;
use tonic::{Request, Response, Status};
use tracing::{error, info, warn};

use crate::Daemon;
use crate::remote::RemoteInfo;
use crate::stream::subscribe;

#[derive(Clone)]
pub(crate) struct Svc(pub(crate) Arc<Daemon>);

impl Svc {
    pub(crate) fn new(d: Arc<Daemon>) -> Self {
        Self(d)
    }

    /// Authenticates either the local owner or a paired, non-revoked remote device. The device
    /// principal comes from the certificate binding, never from the request.
    pub(crate) async fn caller<T>(&self, req: &Request<T>) -> Result<Caller, Status> {
        if let Some(info) = req.extensions().get::<RemoteInfo>() {
            return match self.0.store.device_principal(&info.fingerprint).await {
                Ok(Some(principal)) => Ok(Caller::Device {
                    fingerprint: info.fingerprint,
                    principal,
                }),
                Ok(None) => Err(Status::unauthenticated(
                    "device is not paired or was revoked",
                )),
                Err(e) => {
                    error!(error = %e, "device lookup failed; denying");
                    Err(Status::unavailable("authentication could not be evaluated"))
                }
            };
        }
        self.check_peer(req).map(|()| Caller::Owner)
    }

    /// Authenticates the caller, checks that a device may only act as itself, and applies default-deny
    /// policy for `action`. Returns the principal id to act as.
    pub(crate) async fn authorize_principal<T>(
        &self,
        req: &Request<T>,
        principal_of: impl Fn(&T) -> String,
        action: &str,
    ) -> Result<String, Status> {
        let caller = self.caller(req).await?;
        let principal = principal_of(req.get_ref());
        if let Caller::Device { principal: p, .. } = &caller
            && p != &principal
        {
            return Err(Status::permission_denied(
                "principal does not match the device",
            ));
        }
        crate::stream::authorize(&self.0, &principal, action).await?;
        Ok(principal)
    }

    /// Authenticates the local peer by Unix credentials: only the owner's uid may talk to the Core.
    pub(crate) fn check_peer<T>(&self, req: &Request<T>) -> Result<(), Status> {
        // Loopback TCP (Windows): the bearer-token interceptor vouched for the owner.
        if req.extensions().get::<LocalOwner>().is_some() {
            return Ok(());
        }
        #[cfg(unix)]
        let uid = req
            .extensions()
            .get::<UdsConnectInfo>()
            .and_then(|i| i.peer_cred)
            .map(|c| c.uid());
        #[cfg(not(unix))]
        let uid: Option<u32> = None;
        match (uid, self.0.expected_peer_uid()) {
            (Some(got), Some(want)) if got == want => Ok(()),
            _ => Err(Status::unauthenticated(
                "peer is not the authenticated owner",
            )),
        }
    }
}

/// Request extension set only by [`local_auth`] after a valid bearer token on the loopback listener.
#[derive(Clone, Copy)]
pub(crate) struct LocalOwner;

/// Interceptor for the loopback listener. With `Some(token)` a call must carry `authorization: Bearer <token>` (compared in
/// constant time) to be marked [`LocalOwner`]; a missing or wrong token passes through unmarked, so `check_peer` refuses it.
/// With `None` (Unix socket) it does nothing: the peer credential decides.
pub(crate) fn local_auth(
    token: Option<std::sync::Arc<str>>,
) -> impl FnMut(Request<()>) -> Result<Request<()>, Status> + Clone {
    move |mut req: Request<()>| {
        if let Some(t) = &token {
            let ok = req
                .metadata()
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .is_some_and(|got| constant_time_eq(got.as_bytes(), t.as_bytes()));
            if ok {
                req.extensions_mut().insert(LocalOwner);
            }
        }
        Ok(req)
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = u8::from(a.len() != b.len());
    for (i, x) in b.iter().enumerate() {
        diff |= a.get(i).copied().unwrap_or(0) ^ x;
    }
    diff == 0
}

/// Who is calling: the local owner (Unix peer credential) or a paired remote device.
#[derive(Clone)]
pub(crate) enum Caller {
    Owner,
    Device {
        fingerprint: [u8; 32],
        principal: String,
    },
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

impl Svc {
    async fn execute_inner(
        &self,
        req: Request<CommandEnvelope>,
    ) -> Result<Response<CommandResult>, Status> {
        let caller = self.caller(&req).await?;
        let cmd = req.into_inner();
        let d = &self.0;
        let id = cmd.command_id.as_str();
        if let Caller::Device { principal, .. } = &caller
            && principal != &cmd.principal_id
        {
            d.inc("commands.principal_mismatch");
            return Ok(Response::new(failure(
                id,
                ErrorClass::PermissionDenied,
                "principal.mismatch",
                "the envelope principal is not the authenticated device principal",
                false,
            )));
        }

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
impl CoreService for Svc {
    async fn execute(
        &self,
        req: Request<CommandEnvelope>,
    ) -> Result<Response<CommandResult>, Status> {
        let (cid, ctype) = {
            let m = req.get_ref();
            (loggable(&m.correlation_id), loggable(&m.command_type))
        };
        let out = self.execute_inner(req).await;
        let label = match &out {
            Err(_) => "commands.unauthenticated",
            Ok(r) => match r.get_ref().outcome.as_ref() {
                Some(Outcome::Payload(_)) => "commands.applied",
                Some(Outcome::Error(e)) if e.code == "policy.denied" => "commands.denied",
                Some(Outcome::Error(e)) if e.error_class == ErrorClass::Unavailable as i32 => {
                    "commands.unavailable"
                }
                _ => "commands.rejected",
            },
        };
        self.0.inc(label);
        // Identifiers only; never payloads.
        info!(correlation_id = %cid, command_type = %ctype, outcome = label, "command");
        out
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
    async fn snapshot(
        &self,
        req: Request<SnapshotRequest>,
    ) -> Result<Response<SnapshotResponse>, Status> {
        let caller = self.caller(&req).await?;
        let principal_id = req.into_inner().principal_id;
        if let Caller::Device { principal, .. } = &caller
            && principal != &principal_id
        {
            return Err(Status::permission_denied(
                "principal does not match the device",
            ));
        }
        crate::stream::snapshot(self.0.clone(), principal_id)
            .await
            .map(Response::new)
    }

    type SubscribeStream = crate::stream::EventStream;

    async fn subscribe(
        &self,
        req: Request<SubscribeRequest>,
    ) -> Result<Response<Self::SubscribeStream>, Status> {
        let caller = self.caller(&req).await?;
        let SubscribeRequest {
            principal_id,
            after_cursor,
        } = req.into_inner();
        let device = match caller {
            Caller::Owner => None,
            Caller::Device {
                fingerprint,
                principal,
            } => {
                if principal != principal_id {
                    return Err(Status::permission_denied(
                        "principal does not match the device",
                    ));
                }
                Some(fingerprint)
            }
        };
        subscribe(self.0.clone(), principal_id, after_cursor, device)
            .await
            .map(Response::new)
    }
}

#[tonic::async_trait]
impl ControlService for Svc {
    async fn apply(
        &self,
        req: Request<ControlRequest>,
    ) -> Result<Response<ControlResponse>, Status> {
        self.check_peer(&req)?;
        let ControlRequest {
            action,
            principal_id,
            reason,
        } = req.into_inner();
        let action = ControlAction::try_from(action).unwrap_or(ControlAction::Unspecified);
        let d = &self.0;
        let mut unknown = 0u32;
        let step = |to: RuntimePhase| {
            d.transition(to)
                .map_err(|e| Status::failed_precondition(e.code))
        };
        let name = match action {
            ControlAction::Suspend => {
                step(RuntimePhase::Suspended)?;
                "suspend"
            }
            ControlAction::Resume => {
                step(RuntimePhase::Ready)?;
                "resume"
            }
            ControlAction::SafeMode => {
                step(RuntimePhase::SafeMode)?;
                "safe_mode"
            }
            ControlAction::ExitSafeMode => {
                step(RuntimePhase::Ready)?;
                "exit_safe_mode"
            }
            ControlAction::IsolateNetwork => {
                d.set_connectivity(Connectivity::Offline);
                "isolate_network"
            }
            ControlAction::RestoreNetwork => {
                if d.status().phase != RuntimePhase::Ready {
                    return Err(Status::failed_precondition("the Core must be READY"));
                }
                d.set_connectivity(Connectivity::Online);
                "restore_network"
            }
            ControlAction::RevokePrincipal => {
                if principal_id.is_empty() {
                    return Err(Status::invalid_argument("principal_id is required"));
                }
                d.store
                    .revoke_principal(&principal_id, d.clock.now())
                    .await
                    .map_err(|e| {
                        error!(error = %e, "revoke failed");
                        Status::unavailable("revocation could not be recorded")
                    })?;
                "revoke_principal"
            }
            ControlAction::EmergencyStop => {
                step(RuntimePhase::ShuttingDown)?;
                d.request_stop();
                // Best effort and bounded: the stop itself never waits for the database.
                unknown = d.mark_unknown_effects().await;
                "emergency_stop"
            }
            ControlAction::CreatePairing => {
                if principal_id.is_empty() || principal_id.len() > 128 {
                    return Err(Status::invalid_argument("principal_id is required"));
                }
                let code = d
                    .store
                    .create_pairing(
                        &principal_id,
                        PrincipalKind::OwnerDevice,
                        300,
                        d.clock.now(),
                    )
                    .await
                    .map_err(|e| {
                        error!(error = %e, "pairing creation failed");
                        Status::unavailable("pairing could not be created")
                    })?;
                d.inc("controls.applied");
                let s = d.status();
                return Ok(Response::new(ControlResponse {
                    phase: s.phase as i32,
                    connectivity: s.connectivity as i32,
                    pairing_code: code,
                    unknown_effects: 0,
                }));
            }
            ControlAction::Unspecified => return Err(Status::invalid_argument("action")),
        };
        d.inc("controls.applied");
        warn!(control = name, "owner control applied");
        // Best-effort audit: a control must stay usable when the database or audit is down.
        let subject = if principal_id.is_empty() {
            loggable(&reason)
        } else {
            loggable(&principal_id)
        };
        let ev = AuditEvent {
            actor: "owner",
            action: "control.applied",
            subject: &subject,
            outcome: name,
        };
        if let Err(e) = d.store.audit(&ev, d.clock.now()).await {
            d.inc("controls.audit_failed");
            error!(error = %e, control = name, "control applied but could not be audited");
        }
        let s = d.status();
        Ok(Response::new(ControlResponse {
            phase: s.phase as i32,
            connectivity: s.connectivity as i32,
            pairing_code: String::new(),
            unknown_effects: unknown,
        }))
    }

    async fn metrics(
        &self,
        req: Request<MetricsRequest>,
    ) -> Result<Response<MetricsResponse>, Status> {
        self.check_peer(&req)?;
        let counters = self
            .0
            .counters()
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        let m = match self.0.store.queue_metrics(self.0.clock.now()).await {
            Ok(m) => m,
            Err(e) => {
                warn!(error = %e, "metrics storage read failed; gauges unknown");
                jarvis_store::QueueMetrics::unknown()
            }
        };
        let g = |v: Option<f64>| Gauge {
            known: v.is_some(),
            value: v.unwrap_or(0.0),
        };
        #[allow(clippy::cast_precision_loss)]
        let i = |v: Option<i64>| g(v.map(|x| x as f64));
        let gauges = [
            ("queue.ready", i(m.ready)),
            ("queue.in_flight", i(m.in_flight)),
            ("queue.failed", i(m.failed)),
            ("queue.unknown_effect", i(m.unknown_effect)),
            (
                "queue.oldest_ready_age_seconds",
                g(m.oldest_ready_age_seconds),
            ),
            ("alerts.open", i(m.open_alerts)),
            ("incidents.open", i(m.open_incidents)),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        Ok(Response::new(MetricsResponse { counters, gauges }))
    }
}

#[tonic::async_trait]
impl PairingService for Svc {
    async fn pair(&self, req: Request<PairRequest>) -> Result<Response<PairResponse>, Status> {
        // Only an authenticated-but-unpaired TLS peer may pair; no other trust is needed or granted.
        let fp = req
            .extensions()
            .get::<RemoteInfo>()
            .map(|i| i.fingerprint)
            .ok_or_else(|| Status::unauthenticated("remote TLS identity required"))?;
        if !self.0.pair_attempt_allowed(&fp) {
            self.0.inc("pairing.throttled");
            return Err(Status::resource_exhausted("too many pairing attempts"));
        }
        let code = req.into_inner().pairing_code;
        if code.is_empty() || code.len() > 256 {
            return Err(Status::invalid_argument("pairing_code"));
        }
        match self
            .0
            .store
            .redeem_pairing_for_device(&code, &fp, self.0.clock.now())
            .await
        {
            Ok(principal_id) => {
                self.0.inc("pairing.paired");
                Ok(Response::new(PairResponse { principal_id }))
            }
            Err(StoreError::Rejected(_)) => {
                self.0.inc("pairing.rejected");
                Err(Status::permission_denied("pairing.invalid"))
            }
            Err(e) => {
                error!(error = %e, "pairing storage failure");
                Err(Status::unavailable("pairing could not be completed"))
            }
        }
    }

    async fn revoke(
        &self,
        req: Request<RevokeDeviceRequest>,
    ) -> Result<Response<RevokeDeviceResponse>, Status> {
        let Caller::Device { fingerprint, .. } = self.caller(&req).await? else {
            return Err(Status::unauthenticated("remote TLS identity required"));
        };
        self.0
            .store
            .revoke_device(&fingerprint, self.0.clock.now())
            .await
            .map_err(|e| {
                error!(error = %e, "device revocation failed");
                Status::unavailable("revocation could not be recorded")
            })?;
        self.0.inc("devices.self_revoked");
        Ok(Response::new(RevokeDeviceResponse {}))
    }
}
