use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

use jarvis_contracts::v1::{
    RuntimePhase, core_service_server::CoreServiceServer,
    health_service_server::HealthServiceServer,
};
use jarvis_domain::{Clock, DomainError, RuntimeStatus};
use jarvis_store::{Store, StoreError};
use tokio::net::{UnixListener, UnixStream};
use tokio_stream::wrappers::UnixListenerStream;
use tracing::{info, warn};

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
    /// Another daemon already listens on the socket.
    #[error("another Core is already listening on this socket")]
    AlreadyRunning,
    /// Illegal lifecycle transition.
    #[error("lifecycle: {0}")]
    Lifecycle(#[from] DomainError),
}

/// The Core process state shared by all gRPC services.
pub struct Daemon {
    pub(crate) store: Store,
    pub(crate) clock: Arc<dyn Clock>,
    status: RwLock<RuntimeStatus>,
    /// Peer uid accepted by the services; resolved from the socket owner when `None` at construction.
    peer_uid: RwLock<Option<u32>>,
}

impl Daemon {
    /// Creates a daemon in `INITIALIZING`. `peer_uid = None` means "the user running this process".
    #[must_use]
    pub fn new(store: Store, clock: Arc<dyn Clock>, peer_uid: Option<u32>) -> Arc<Self> {
        Arc::new(Self {
            store,
            clock,
            status: RwLock::new(RuntimeStatus::default()),
            peer_uid: RwLock::new(peer_uid),
        })
    }

    /// Applies migrations and enters `READY`. A failure leaves the daemon in `INITIALIZING`.
    pub async fn start(&self) -> Result<(), ServeError> {
        self.store.migrate().await?;
        self.transition(RuntimePhase::Ready)?;
        info!("core ready");
        Ok(())
    }

    /// Requests a lifecycle transition; illegal ones are rejected without changing state.
    pub fn transition(&self, to: RuntimePhase) -> Result<(), DomainError> {
        let mut s = self.status.write().unwrap_or_else(PoisonError::into_inner);
        let from = s.phase;
        s.transition(to)?;
        info!(?from, ?to, "phase transition");
        Ok(())
    }

    /// Snapshot of the current runtime status.
    #[must_use]
    pub fn status(&self) -> RuntimeStatus {
        *self.status.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn expected_peer_uid(&self) -> Option<u32> {
        *self.peer_uid.read().unwrap_or_else(PoisonError::into_inner)
    }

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
        let svc = Svc::new(self.clone());
        let this = self.clone();
        let result = tonic::transport::Server::builder()
            .add_service(CoreServiceServer::new(svc.clone()))
            .add_service(HealthServiceServer::new(svc))
            .serve_with_incoming_shutdown(UnixListenerStream::new(listener), async move {
                shutdown.await;
                if let Err(e) = this.transition(RuntimePhase::ShuttingDown) {
                    warn!(code = e.code, "shutdown transition refused");
                }
            })
            .await;
        // Best-effort final transitions; STOPPED is reachable only through SHUTTING_DOWN.
        let _ = self.transition(RuntimePhase::ShuttingDown);
        let _ = self.transition(RuntimePhase::Stopped);
        let _ = std::fs::remove_file(socket);
        result.map_err(Into::into)
    }
}
