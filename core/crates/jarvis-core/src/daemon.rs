#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

#[cfg(unix)]
use jarvis_contracts::v1::worker_service_server::WorkerServiceServer;
use jarvis_contracts::v1::{
    Connectivity, RuntimePhase, agent_service_server::AgentServiceServer,
    automation_service_server::AutomationServiceServer,
    connector_service_server::ConnectorServiceServer, control_service_server::ControlServiceServer,
    conversation_service_server::ConversationServiceServer, core_service_server::CoreServiceServer,
    event_service_server::EventServiceServer, health_service_server::HealthServiceServer,
    memory_service_server::MemoryServiceServer, pairing_service_server::PairingServiceServer,
    security_service_server::SecurityServiceServer, system_service_server::SystemServiceServer,
    tool_service_server::ToolServiceServer,
};
use jarvis_domain::{Clock, DomainError, RuntimeStatus};
use jarvis_store::{Store, StoreError};
use time::{Duration, OffsetDateTime};
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
#[cfg(unix)]
use tokio_stream::wrappers::UnixListenerStream;
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::service::Svc;

/// Errors starting or serving the daemon.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// Database or migration failure.
    #[error("store: {0}")]
    Store(#[from] StoreError),
    /// Socket I/O failure.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// gRPC transport failure.
    #[error("transport: {0}")]
    Transport(#[from] tonic::transport::Error),
    /// A lifecycle transition was refused (stable code).
    #[error("transition refused: {0}")]
    Domain(&'static str),
    /// Another daemon already listens on the socket.
    #[error("another Core is already listening on this socket")]
    AlreadyRunning,
    /// Illegal lifecycle transition.
    #[error("lifecycle: {0}")]
    Lifecycle(#[from] DomainError),
}

const DEFAULT_LEASE_TTL: Duration = Duration::seconds(30);

/// Bookkeeping of the lease renewal loop (see [`Daemon::keep_lease`]).
#[derive(Default)]
struct LeaseWatch {
    first_failure: Option<OffsetDateTime>,
    /// SAFE_MODE was entered by this loop (not by the owner), so this loop may also leave it.
    auto_safe: bool,
}

/// The Core process state shared by all gRPC services.
pub struct Daemon {
    pub(crate) store: Store,
    pub(crate) clock: Arc<dyn Clock>,
    holder: Uuid,
    lease_ttl: Duration,
    stop: tokio::sync::Notify,
    stopping: std::sync::atomic::AtomicBool,
    enforcement_ms: std::sync::atomic::AtomicU64,
    pair_attempts: std::sync::Mutex<std::collections::HashMap<[u8; 32], (std::time::Instant, u32)>>,
    counters: std::sync::Mutex<std::collections::BTreeMap<&'static str, u64>>,
    pub(crate) events: tokio::sync::Notify,
    /// Last seen state of the workspace (path to modification time and size), for file-change events.
    pub(crate) ws_snapshot:
        std::sync::Mutex<Option<std::collections::HashMap<String, (i128, u64)>>>,
    status: RwLock<RuntimeStatus>,
    /// Peer uid accepted by the services; resolved from the socket owner when `None` at construction.
    peer_uid: RwLock<Option<u32>>,
    /// The inference gateway, when the Core was configured with providers.
    pub(crate) inference: std::sync::OnceLock<Arc<crate::inference::InferenceGateway>>,
    /// What the inference gateway is bound to, for the overview.
    pub(crate) inference_info: std::sync::OnceLock<InferenceInfo>,
    pub(crate) workspace: std::sync::OnceLock<std::path::PathBuf>,
    /// OAuth token endpoint; Google's unless a loopback test endpoint was configured at startup.
    pub(crate) oauth_token: std::sync::OnceLock<crate::http::Endpoint>,
    /// Test seam: loopback port that replaces Google's API hosts for owner reads.
    pub(crate) google_api_port: std::sync::OnceLock<u16>,
    pub(crate) oauth_pending: std::sync::Mutex<jarvis_domain::oauth::Pendings>,
    pub(crate) tool_caps: Arc<crate::tool_cap::ToolCaps>,
    /// Directory holding `latest.json` from `jarvis-eval bench --record`.
    pub(crate) eval_dir: std::sync::OnceLock<std::path::PathBuf>,
    /// Local embedding model for memory search; absent means lexical search only.
    pub(crate) memory_embed: std::sync::OnceLock<Arc<crate::memory_embed::MemoryEmbedder>>,
    pub(crate) device_tasks: crate::device_tool_svc::DeviceTasks,
    /// GitHub connector (ADR-045): token, the one login it may act for, and where to reach the API. Absent: no GitHub tool runs.
    pub(crate) github: std::sync::OnceLock<crate::github::Github>,
    pub(crate) web_search: std::sync::OnceLock<crate::websearch::WebSearch>,
    /// Where paired devices leave settings requests for the host app (ADR-048).
    pub(crate) settings_inbox: std::sync::OnceLock<std::path::PathBuf>,
    /// Owner principal whose memory is exchanged with the peer Core (ADR-049); sync is off while unset.
    pub(crate) sync_owner: std::sync::OnceLock<String>,
    pub(crate) proposals:
        std::sync::Mutex<std::collections::HashMap<uuid::Uuid, crate::tools::Proposal>>,
    model_in_flight: std::sync::atomic::AtomicU32,
    model_requests: std::sync::Mutex<std::collections::VecDeque<std::time::Instant>>,
}

/// Static description of the configured inference binding (no key, no endpoint secrets).
#[derive(Debug, Clone)]
pub struct InferenceInfo {
    /// Provider name.
    pub provider: String,
    /// Model id.
    pub model_id: String,
    /// Connector host used.
    pub host: String,
    /// Connector port used.
    pub port: u16,
}

/// Counts a model request while it is running; dropping it ends the in-flight state.
pub(crate) struct ModelRequestGuard(Arc<Daemon>);

impl Drop for ModelRequestGuard {
    fn drop(&mut self) {
        self.0
            .model_in_flight
            .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Daemon {
    /// Attaches the inference gateway used by the conversation path (once).
    pub fn set_inference(&self, gw: Arc<crate::inference::InferenceGateway>) -> bool {
        self.inference.set(gw).is_ok()
    }

    /// Proposes the built-in orchestrator and sub-agents to the owner. Idempotent: a version already on record is left alone,
    /// and nothing here approves anything: every agent stays `PROPOSED` until the owner approves its exact manifest.
    /// Returns how many were newly recorded.
    pub async fn register_builtin_agents(&self, proposer: &str) -> Result<usize, StoreError> {
        let catalogue: Vec<&str> = jarvis_domain::tool::MANIFESTS
            .iter()
            .map(|m| m.name)
            .collect();
        let mut added = 0;
        for m in jarvis_domain::orchestrator::builtin_agents() {
            match self
                .store
                .propose_agent(&m, &catalogue, proposer, self.clock.now())
                .await
            {
                Ok(_) => added += 1,
                Err(StoreError::Rejected(d)) if d.code == "agent.version_exists" => {}
                Err(e) => return Err(e),
            }
        }
        Ok(added)
    }

    /// Loads the local embedding model (hash-pinned files in `dir`) for hybrid memory search.
    ///
    /// # Errors
    /// The model files are missing, differ from the pinned hashes, or were already set.
    pub fn set_memory_embedder(&self, dir: &Path) -> Result<(), String> {
        let m = crate::memory_embed::MemoryEmbedder::load(dir)?;
        self.memory_embed
            .set(Arc::new(m))
            .map_err(|_| "the embedding model is already set".to_owned())
    }

    /// Where the latest benchmark summary lives. Set once at startup.
    pub fn set_eval_dir(&self, dir: &Path) -> bool {
        self.eval_dir.set(dir.to_path_buf()).is_ok()
    }

    /// The store.
    #[must_use]
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Records what the gateway is bound to (once).
    pub fn set_inference_info(&self, info: InferenceInfo) -> bool {
        self.inference_info.set(info).is_ok()
    }

    pub(crate) fn begin_model_request(self: &Arc<Self>) -> ModelRequestGuard {
        self.model_in_flight
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.inc("inference.requests");
        let mut q = self
            .model_requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        q.push_back(std::time::Instant::now());
        ModelRequestGuard(self.clone())
    }

    pub(crate) fn model_in_flight(&self) -> u32 {
        self.model_in_flight
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn model_requests_last_minute(&self) -> u32 {
        let mut q = self
            .model_requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let cutoff = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(60));
        while let (Some(f), Some(c)) = (q.front(), cutoff) {
            if *f < c {
                q.pop_front();
            } else {
                break;
            }
        }
        u32::try_from(q.len()).unwrap_or(u32::MAX)
    }

    /// Creates a daemon in `INITIALIZING`. `peer_uid = None` means "the user running this process".
    #[must_use]
    pub fn new(store: Store, clock: Arc<dyn Clock>, peer_uid: Option<u32>) -> Arc<Self> {
        Arc::new(Self {
            store,
            clock,
            holder: Uuid::new_v4(),
            lease_ttl: DEFAULT_LEASE_TTL,
            stop: tokio::sync::Notify::new(),
            stopping: std::sync::atomic::AtomicBool::new(false),
            enforcement_ms: std::sync::atomic::AtomicU64::new(1000),
            pair_attempts: std::sync::Mutex::default(),
            counters: std::sync::Mutex::default(),
            events: tokio::sync::Notify::new(),
            ws_snapshot: std::sync::Mutex::new(None),
            status: RwLock::new(RuntimeStatus::default()),
            peer_uid: RwLock::new(peer_uid),
            inference: std::sync::OnceLock::new(),
            inference_info: std::sync::OnceLock::new(),
            workspace: std::sync::OnceLock::new(),
            oauth_token: std::sync::OnceLock::new(),
            google_api_port: std::sync::OnceLock::new(),
            oauth_pending: std::sync::Mutex::default(),
            tool_caps: Arc::default(),
            proposals: std::sync::Mutex::default(),
            eval_dir: std::sync::OnceLock::new(),
            memory_embed: std::sync::OnceLock::new(),
            device_tasks: crate::device_tool_svc::DeviceTasks::default(),
            github: std::sync::OnceLock::new(),
            web_search: std::sync::OnceLock::new(),
            settings_inbox: std::sync::OnceLock::new(),
            sync_owner: std::sync::OnceLock::new(),
            model_in_flight: std::sync::atomic::AtomicU32::new(0),
            model_requests: std::sync::Mutex::default(),
        })
    }

    /// Like [`Daemon::new`] with an explicit lease TTL (renewed every third of it).
    #[must_use]
    pub fn with_lease_ttl(
        store: Store,
        clock: Arc<dyn Clock>,
        peer_uid: Option<u32>,
        ttl: Duration,
    ) -> Arc<Self> {
        let d = Self::new(store, clock, peer_uid);
        match Arc::try_unwrap(d) {
            Ok(mut inner) => {
                inner.lease_ttl = ttl;
                Arc::new(inner)
            }
            Err(shared) => shared,
        }
    }

    /// Applies migrations, takes the exclusive Core lease, runs recovery and enters `READY`.
    /// A failure (including a lease held by another instance) leaves the daemon in `INITIALIZING`.
    pub async fn start(&self) -> Result<(), ServeError> {
        self.store.migrate().await?;
        let epoch = self
            .store
            .acquire_core_lease(self.holder, self.lease_ttl, self.clock.now())
            .await?;
        let rec = self.store.recover(self.clock.now()).await?;
        info!(
            epoch,
            undelivered = rec.undelivered,
            expired_claims = rec.expired_claims,
            "recovery complete"
        );
        // The lease is exclusive, so any attempt still ACTIVE belongs to a previous Core that died
        // or was killed: revoke it. Effects that were in flight become UNKNOWN, never re-sent blindly.
        let rc = self.store.reconcile_leases(self.clock.now(), true).await?;
        info!(
            expired_attempts = rc.expired_attempts,
            unknown_effects = rc.unknown_effects,
            requeued = rc.requeued,
            "task reconciliation complete"
        );
        let interrupted = self
            .store
            .interrupt_orphan_goal_runs(self.clock.now())
            .await?;
        if interrupted > 0 {
            info!(
                interrupted,
                "autonomous runs interrupted by a restart were closed as failed"
            );
        }
        self.transition(RuntimePhase::Ready)?;
        self.set_connectivity(Connectivity::Online);
        std::sync::LazyLock::force(&crate::system::BOOTED);
        info!("core ready");
        Ok(())
    }

    /// Containment for an incident (REQ-INC-002): suspends autonomy (no new dispatch), isolates
    /// the network (no new external effects) and revokes the named principals (workers, devices,
    /// agents). Evidence is preserved: nothing is deleted and the audit chain keeps verifying.
    pub async fn contain_incident(
        &self,
        incident: uuid::Uuid,
        isolate_network: bool,
        revoke_principals: &[String],
    ) -> Result<(), ServeError> {
        let now = self.clock.now();
        if self.status().phase == RuntimePhase::Ready {
            self.transition(RuntimePhase::Suspended)
                .map_err(|e| ServeError::Domain(e.code))?;
        }
        if isolate_network {
            self.set_connectivity(Connectivity::Offline);
        }
        for p in revoke_principals {
            self.store.revoke_principal(p, now).await?;
        }
        let what = format!(
            "suspend=true isolate={isolate_network} revoked_principals={}",
            revoke_principals.len()
        );
        self.store.mark_contained(incident, &what, now).await?;
        self.inc("incidents.contained");
        Ok(())
    }

    /// Sets how often open streams re-check that their principal or device is still trusted
    /// (REQ-IAM-005). Bounded to 50 ms..=60 s.
    pub fn set_enforcement_interval(&self, every: std::time::Duration) {
        let ms = u64::try_from(every.as_millis())
            .unwrap_or(60_000)
            .clamp(50, 60_000);
        self.enforcement_ms
            .store(ms, std::sync::atomic::Ordering::Relaxed);
    }

    /// The configured enforcement interval.
    #[must_use]
    pub fn enforcement_interval(&self) -> std::time::Duration {
        std::time::Duration::from_millis(
            self.enforcement_ms
                .load(std::sync::atomic::Ordering::Relaxed),
        )
    }

    /// Claims the next task for a worker. Refused (returns `None`) unless the Core is `READY`, so
    /// suspension, emergency stop, safe mode and shutdown all stop new dispatch (REQ-CORE-004).
    pub async fn claim_task(
        &self,
        worker_id: &str,
        lease_ttl: time::Duration,
    ) -> Result<Option<jarvis_store::Claim>, ServeError> {
        if self.status().phase != RuntimePhase::Ready {
            self.inc("tasks.dispatch_refused");
            return Ok(None);
        }
        let c = self
            .store
            .claim_task(worker_id, lease_ttl, self.clock.now())
            .await?;
        if c.is_some() {
            self.inc("tasks.dispatched");
        }
        Ok(c)
    }

    /// Cancels a run: no further dispatch, leases revoked, uncertain effects recorded.
    pub async fn cancel_run(
        &self,
        run_id: uuid::Uuid,
    ) -> Result<jarvis_store::CancelReport, ServeError> {
        let r = self.store.cancel_run(run_id, self.clock.now()).await?;
        self.inc("runs.cancelled");
        Ok(r)
    }

    /// Requests a lifecycle transition; illegal ones are rejected without changing state.
    pub fn transition(&self, to: RuntimePhase) -> Result<(), DomainError> {
        let mut s = self.status.write().unwrap_or_else(PoisonError::into_inner);
        let from = s.phase;
        s.transition(to)?;
        info!(?from, ?to, "phase transition");
        Ok(())
    }

    /// Sets connectivity (network isolation control). Independent of the lifecycle phase.
    pub fn set_connectivity(&self, c: Connectivity) {
        let mut s = self.status.write().unwrap_or_else(PoisonError::into_inner);
        s.connectivity = c;
        info!(?c, "connectivity changed");
    }

    /// Whether outbound effects may be attempted: READY and not isolated.
    #[must_use]
    pub fn egress_allowed(&self) -> bool {
        let s = self.status();
        s.phase == RuntimePhase::Ready && s.connectivity == Connectivity::Online
    }

    /// Asks `serve` to begin shutdown now, without waiting for any dependency.
    pub fn request_stop(&self) {
        self.stopping
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.stop.notify_waiters();
    }

    /// At most 5 pairing attempts per certificate per minute; the table is bounded.
    pub(crate) fn pair_attempt_allowed(&self, fp: &[u8; 32]) -> bool {
        let mut m = self
            .pair_attempts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let now = std::time::Instant::now();
        if m.len() > 1024 {
            m.retain(|_, (t, _)| now.duration_since(*t) < std::time::Duration::from_secs(60));
            if m.len() > 1024 {
                return false;
            }
        }
        let e = m.entry(*fp).or_insert((now, 0));
        if now.duration_since(e.0) >= std::time::Duration::from_secs(60) {
            *e = (now, 0);
        }
        e.1 += 1;
        e.1 <= 5
    }

    /// Serves the remote services (Core, Events, Pairing only; never Control or Health) over
    /// mutually authenticated TLS until `shutdown` resolves or the Core stops.
    pub async fn serve_remote(
        self: &Arc<Self>,
        listener: tokio::net::TcpListener,
        tls: Arc<rustls::ServerConfig>,
        shutdown: impl std::future::Future<Output = ()>,
    ) -> Result<(), ServeError> {
        let svc = Svc::new(self.clone());
        let this = self.clone();
        tonic::transport::Server::builder()
            .add_service(CoreServiceServer::new(svc.clone()))
            .add_service(EventServiceServer::new(svc.clone()))
            .add_service(ConversationServiceServer::new(svc.clone()))
            .add_service(AutomationServiceServer::new(
                crate::automation_svc::ReadOnlyAutomation(svc.clone()),
            ))
            .add_service(MemoryServiceServer::new(crate::memory::ReadOnlyMemory(
                svc.clone(),
            )))
            .add_service(ConnectorServiceServer::new(
                crate::connector_svc::ReadOnlyConnector(svc.clone()),
            ))
            .add_service(ToolServiceServer::new(crate::tools::ReadOnlyTools(
                svc.clone(),
            )))
            .add_service(
                jarvis_contracts::v1::device_tool_service_server::DeviceToolServiceServer::new(
                    crate::device_tool_svc::DeviceTools(svc.clone()),
                ),
            )
            .add_service(AgentServiceServer::new(crate::agent_svc::ReadOnlyAgents(
                svc.clone(),
            )))
            .add_service(SecurityServiceServer::new(
                crate::security_svc::ReadOnlySecurity(svc.clone()),
            ))
            .add_service(SystemServiceServer::new(svc.clone()))
            .add_service(
                jarvis_contracts::v1::evaluation_service_server::EvaluationServiceServer::new(
                    svc.clone(),
                ),
            )
            .add_service(
                jarvis_contracts::v1::settings_service_server::SettingsServiceServer::new(
                    svc.clone(),
                ),
            )
            .add_service(
                jarvis_contracts::v1::sync_service_server::SyncServiceServer::new(svc.clone()),
            )
            .add_service(PairingServiceServer::new(svc))
            .serve_with_incoming_shutdown(crate::remote::incoming(listener, tls), async move {
                tokio::select! {
                    () = shutdown => {}
                    () = this.stopped() => {}
                }
            })
            .await
            .map_err(Into::into)
    }

    #[cfg(unix)]
    /// Serves ONLY `WorkerService` on its own private Unix socket (mode 0600, peer-uid checked).
    pub async fn serve_workers(
        self: &Arc<Self>,
        socket: &Path,
        shutdown: impl std::future::Future<Output = ()>,
    ) -> Result<(), ServeError> {
        if UnixStream::connect(socket).await.is_ok() {
            return Err(ServeError::AlreadyRunning);
        }
        match std::fs::remove_file(socket) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let listener = UnixListener::bind(socket)?;
        std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
        {
            let mut p = self
                .peer_uid
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            if p.is_none() {
                *p = Some(std::fs::metadata(socket)?.uid());
            }
        }
        let this = self.clone();
        let r = tonic::transport::Server::builder()
            .add_service(WorkerServiceServer::new(Svc::new(self.clone())))
            .serve_with_incoming_shutdown(UnixListenerStream::new(listener), async move {
                tokio::select! {
                    () = shutdown => {}
                    () = this.stopped() => {}
                }
            })
            .await;
        let _ = std::fs::remove_file(socket);
        r.map_err(Into::into)
    }

    /// Resolves once a stop was requested (by any number of waiters).
    async fn stopped(&self) {
        loop {
            let n = self.stop.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if self.stopping.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            n.await;
        }
    }

    pub(crate) fn inc(&self, name: &'static str) {
        let mut m = self.counters.lock().unwrap_or_else(PoisonError::into_inner);
        *m.entry(name).or_insert(0) += 1;
    }

    /// Snapshot of the in-process counters.
    #[must_use]
    pub fn counters(&self) -> std::collections::BTreeMap<&'static str, u64> {
        self.counters
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Snapshot of the current runtime status.
    #[must_use]
    pub fn status(&self) -> RuntimeStatus {
        *self.status.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn expected_peer_uid(&self) -> Option<u32> {
        *self.peer_uid.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// One round of lease upkeep. Returns whether the Core is healthy and may do its periodic work.
    ///
    /// SAFE_MODE is entered only for a reason that is real and lasting, and left again on its own once the reason is gone:
    /// * a rejected renewal is first retried as a re-acquisition. That tells "another Core took over" (real: SAFE_MODE) apart
    ///   from "my own lease lapsed" (the Mac slept, the process stalled: nobody else holds it, so simply take it back);
    /// * an unreachable store is tolerated for one lease TTL, after which the lease is lost anyway.
    ///
    /// A SAFE_MODE the owner asked for is never undone here.
    async fn keep_lease(&self, w: &mut LeaseWatch) -> bool {
        use jarvis_store::StoreError;
        let now = self.clock.now();
        let outcome = match self
            .store
            .renew_core_lease(self.holder, self.lease_ttl, now)
            .await
        {
            Ok(()) => Ok(()),
            Err(StoreError::Rejected(_)) => self
                .store
                .acquire_core_lease(self.holder, self.lease_ttl, now)
                .await
                .map(|_| ()),
            Err(e) => Err(e),
        };
        match outcome {
            Ok(()) => {
                w.first_failure = None;
                if w.auto_safe {
                    w.auto_safe = false;
                    if self.status().phase == RuntimePhase::SafeMode
                        && self.transition(RuntimePhase::Ready).is_ok()
                    {
                        info!("core lease is healthy again; left SAFE_MODE");
                    }
                }
                true
            }
            Err(StoreError::Rejected(d)) => {
                error!(
                    code = d.code,
                    "another Core holds the lease; entering SAFE_MODE"
                );
                self.enter_safe_mode_automatically(w);
                false
            }
            Err(e) => {
                let first = *w.first_failure.get_or_insert(now);
                warn!(error = %e, "core lease renewal failed (store unreachable?)");
                if now - first >= self.lease_ttl {
                    error!("lease could not be renewed for a full TTL; entering SAFE_MODE");
                    self.enter_safe_mode_automatically(w);
                }
                false
            }
        }
    }

    fn enter_safe_mode_automatically(&self, w: &mut LeaseWatch) {
        if self.status().phase != RuntimePhase::SafeMode
            && self.transition(RuntimePhase::SafeMode).is_ok()
        {
            w.auto_safe = true;
        }
    }

    #[cfg(unix)]
    /// Serves gRPC on a Unix socket (mode 0600) until `shutdown` resolves, then runs the
    /// `SHUTTING_DOWN` → `STOPPED` sequence and removes the socket.
    pub async fn serve(
        self: &Arc<Self>,
        socket: &Path,
        shutdown: impl std::future::Future<Output = ()>,
    ) -> Result<(), ServeError> {
        if UnixStream::connect(socket).await.is_ok() {
            return Err(ServeError::AlreadyRunning);
        }
        match std::fs::remove_file(socket) {
            Ok(()) => warn!("removed stale socket"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let listener = UnixListener::bind(socket)?;
        std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
        {
            let mut p = self
                .peer_uid
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            if p.is_none() {
                *p = Some(std::fs::metadata(socket)?.uid());
            }
        }
        let r = self
            .run_serving(UnixListenerStream::new(listener), None, shutdown)
            .await;
        let _ = std::fs::remove_file(socket);
        r
    }
    /// Serves the owner's gRPC on a loopback TCP listener, for platforms without Unix sockets (Windows, ADR-049).
    /// There is no peer credential on TCP, so every call must carry `authorization: Bearer <token>`; the token is compared
    /// in constant time and a call without it is refused like a peer that is not the owner.
    ///
    /// # Errors
    /// The listener is not bound to a loopback address, or serving failed.
    pub async fn serve_loopback(
        self: &Arc<Self>,
        listener: tokio::net::TcpListener,
        token: &str,
        shutdown: impl std::future::Future<Output = ()>,
    ) -> Result<(), ServeError> {
        if !listener.local_addr()?.ip().is_loopback() || token.len() < 32 {
            return Err(ServeError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "the owner listener must be loopback-only and the token at least 32 characters",
            )));
        }
        self.run_serving(
            tokio_stream::wrappers::TcpListenerStream::new(listener),
            Some(Arc::from(token)),
            shutdown,
        )
        .await
    }

    /// Runs the services on `incoming` until `shutdown` resolves, then the `SHUTTING_DOWN` → `STOPPED` sequence.
    /// `token` is `Some` for a loopback TCP listener: every call must then carry `authorization: Bearer <token>`.
    async fn run_serving<I, IO, IE>(
        self: &Arc<Self>,
        incoming: I,
        token: Option<Arc<str>>,
        shutdown: impl std::future::Future<Output = ()>,
    ) -> Result<(), ServeError>
    where
        I: tokio_stream::Stream<Item = Result<IO, IE>>,
        IO: tokio::io::AsyncRead
            + tokio::io::AsyncWrite
            + tonic::transport::server::Connected
            + Unpin
            + Send
            + 'static,
        IE: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        let svc = Svc::new(self.clone());
        let renewer = self.clone();
        let renew_every = std::time::Duration::from_secs(
            u64::try_from((self.lease_ttl.whole_seconds() / 3).max(1)).unwrap_or(1),
        );
        let renew = tokio::spawn(async move {
            let mut tick = tokio::time::interval(renew_every);
            // After the Mac slept the timer must not fire a burst of catch-up ticks.
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            tick.tick().await;
            let mut watch = LeaseWatch::default();
            loop {
                tick.tick().await;
                if !renewer.keep_lease(&mut watch).await {
                    continue;
                }
                // Workers that stopped heartbeating lose their lease; their effects become UNKNOWN.
                if let Err(e) = renewer
                    .store
                    .reconcile_leases(renewer.clock.now(), false)
                    .await
                {
                    warn!(error = %e, "lease reconciliation failed");
                }
                // Autonomy runs inside the Core, never in a client: due triggers fire, expired goals
                // pause, overlong autonomous runs stop. Every step is gated by the owner's policy.
                let now = renewer.clock.now();
                match renewer.store.poll_triggers(now).await {
                    Ok(fired) => {
                        for (_, outcome) in fired {
                            if let jarvis_store::FireOutcome::Started(run) = outcome {
                                // Each started run is carried out in its own task so a slow step never delays the loop.
                                let d = renewer.clone();
                                tokio::spawn(async move { d.run_goal_steps(run).await });
                            }
                        }
                    }
                    Err(e) => warn!(error = %e, "trigger poll failed"),
                }
                renewer.workspace_events(now).await;
                if let Err(e) = renewer.store.expire_goals(now).await {
                    warn!(error = %e, "goal expiry failed");
                }
                if let Err(e) = renewer.store.reap_overlong_runs(now).await {
                    warn!(error = %e, "overlong run reaping failed");
                }
            }
        });
        let this = self.clone();
        let result = tonic::transport::Server::builder()
            .layer(tonic::service::InterceptorLayer::new(
                crate::service::local_auth(token),
            ))
            .add_service(CoreServiceServer::new(svc.clone()))
            .add_service(ControlServiceServer::new(svc.clone()))
            .add_service(EventServiceServer::new(svc.clone()))
            .add_service(ConversationServiceServer::new(svc.clone()))
            .add_service(SystemServiceServer::new(svc.clone()))
            .add_service(ToolServiceServer::new(svc.clone()))
            .add_service(MemoryServiceServer::new(svc.clone()))
            .add_service(ConnectorServiceServer::new(svc.clone()))
            .add_service(AgentServiceServer::new(svc.clone()))
            .add_service(AutomationServiceServer::new(svc.clone()))
            .add_service(SecurityServiceServer::new(svc.clone()))
            .add_service(
                jarvis_contracts::v1::settings_service_server::SettingsServiceServer::new(
                    svc.clone(),
                ),
            )
            .add_service(
                jarvis_contracts::v1::evaluation_service_server::EvaluationServiceServer::new(
                    svc.clone(),
                ),
            )
            .add_service(HealthServiceServer::new(svc))
            .serve_with_incoming_shutdown(incoming, async move {
                tokio::select! {
                    () = shutdown => {}
                    () = this.stopped() => {}
                }
                if let Err(e) = this.transition(RuntimePhase::ShuttingDown) {
                    warn!(code = e.code, "shutdown transition refused");
                }
            })
            .await;
        // Best-effort final transitions; STOPPED is reachable only through SHUTTING_DOWN.
        let _ = self.transition(RuntimePhase::ShuttingDown);
        renew.abort();
        // Drain: revoke every worker lease before giving up the Core lease (REQ-RUN-004).
        if let Err(e) = self.store.reconcile_leases(self.clock.now(), true).await {
            warn!(error = %e, "could not revoke task leases at shutdown");
        }
        if let Err(e) = self.store.release_core_lease(self.holder).await {
            warn!(error = %e, "could not release the core lease");
        }
        let _ = self.transition(RuntimePhase::Stopped);
        result.map_err(Into::into)
    }
}
