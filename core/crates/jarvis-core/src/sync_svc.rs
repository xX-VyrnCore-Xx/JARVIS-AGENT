//! `SyncService` (ADR-049): the Mac Core and the Windows Core of one owner exchange memory and the personalization switch.
//!
//! Server side: mounted on the remote (mTLS) listener only. The caller must be a device paired as the dedicated sync
//! principal, which holds the single action `sync.exchange`; a phone or a laptop paired as the owner cannot call it. The
//! response is built before the request is applied, then the request is merged. Client side: [`run`] exchanges with the peer
//! on an interval; an absent peer is normal (the Mac may be off) and only logged at debug level.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use jarvis_contracts::v1::{
    MemoryRecord, SyncBundle, SyncMemory as PbMemory, SyncRevision,
    sync_service_client::SyncServiceClient, sync_service_server::SyncService,
};
use jarvis_store::{MemoryRow, SyncMemory, SyncSnapshot};
use tonic::transport::{Channel, Endpoint};
use tonic::{Request, Response, Status};
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::daemon::Daemon;
use crate::service::Svc;

/// Memories a bundle may carry: a hostile or broken peer cannot make this Core hold an unbounded request in memory.
const MAX_MEMORIES: usize = 20_000;

fn to_pb(s: &SyncSnapshot) -> SyncBundle {
    SyncBundle {
        principal_id: String::new(),
        memories: s
            .memories
            .iter()
            .map(|m| PbMemory {
                record: Some(MemoryRecord {
                    memory_id: m.row.memory_id.to_string(),
                    memory_type: m.row.mtype.clone(),
                    scope: m.row.scope.clone(),
                    classification: m.row.classification.clone(),
                    content: m.row.content.clone(),
                    source_kind: m.row.source_kind.clone(),
                    source_ref: m.row.source_ref.clone(),
                    confirmed: m.row.confirmed,
                    confidence: m.row.confidence.unwrap_or(0.0),
                    valid_until: m.row.valid_until.unwrap_or(0),
                    retention_days: u32::try_from(m.row.retention_days.unwrap_or(0)).unwrap_or(0),
                    revision: m.row.revision,
                    created_at: m.row.created_at,
                    updated_at: m.row.updated_at,
                }),
                history: m
                    .history
                    .iter()
                    .map(|(revision, content, reason)| SyncRevision {
                        revision: *revision,
                        content: content.clone(),
                        reason: reason.clone(),
                    })
                    .collect(),
                attr_key: m.attr_key.clone().unwrap_or_default(),
            })
            .collect(),
        forgotten_memory_ids: s.forgotten.iter().map(ToString::to_string).collect(),
        has_personalization: s.personalization.is_some(),
        personalization_enabled: s.personalization.is_some_and(|p| p.0),
        personalization_changed_at: s.personalization.map_or(0, |p| p.1),
    }
}

/// Reads a peer's bundle. Anything malformed is refused whole: a half-understood bundle is never applied.
pub(crate) fn from_pb(b: &SyncBundle) -> Result<SyncSnapshot, &'static str> {
    if b.memories.len() > MAX_MEMORIES || b.forgotten_memory_ids.len() > MAX_MEMORIES * 4 {
        return Err("bundle too large");
    }
    let mut memories = Vec::with_capacity(b.memories.len());
    for m in &b.memories {
        let r = m.record.as_ref().ok_or("memory without a record")?;
        let memory_id = Uuid::parse_str(&r.memory_id).map_err(|_| "bad memory id")?;
        memories.push(SyncMemory {
            row: MemoryRow {
                memory_id,
                principal: String::new(),
                mtype: r.memory_type.clone(),
                scope: r.scope.clone(),
                classification: r.classification.clone(),
                content: r.content.clone(),
                source_kind: r.source_kind.clone(),
                source_ref: r.source_ref.clone(),
                confirmed: r.confirmed,
                confidence: (r.confidence > 0.0).then_some(r.confidence),
                valid_until: (r.valid_until != 0).then_some(r.valid_until),
                retention_days: (r.retention_days != 0)
                    .then(|| i32::try_from(r.retention_days).unwrap_or(i32::MAX)),
                revision: r.revision,
                created_at: r.created_at,
                updated_at: r.updated_at,
            },
            history: m
                .history
                .iter()
                .map(|h| (h.revision, h.content.clone(), h.reason.clone()))
                .collect(),
            attr_key: (!m.attr_key.is_empty()).then(|| m.attr_key.clone()),
        });
    }
    let forgotten = b
        .forgotten_memory_ids
        .iter()
        .map(|s| Uuid::parse_str(s).map_err(|_| "bad forgotten id"))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(SyncSnapshot {
        memories,
        forgotten,
        personalization: b
            .has_personalization
            .then_some((b.personalization_enabled, b.personalization_changed_at)),
    })
}

#[tonic::async_trait]
impl SyncService for Svc {
    async fn exchange(&self, req: Request<SyncBundle>) -> Result<Response<SyncBundle>, Status> {
        self.authorize_principal(&req, |b| b.principal_id.clone(), "sync.exchange")
            .await?;
        let owner = self
            .0
            .sync_owner
            .get()
            .cloned()
            .ok_or_else(|| Status::failed_precondition("sync is not enabled on this Core"))?;
        let incoming = from_pb(req.get_ref()).map_err(Status::invalid_argument)?;
        let store = &self.0.store;
        let offer = store.sync_snapshot(&owner).await.map_err(|e| {
            warn!(error = %e, "sync: could not read local state");
            Status::unavailable("sync could not read local state")
        })?;
        let applied = store
            .sync_apply(&owner, &incoming, self.0.clock.now())
            .await
            .map_err(|e| {
                warn!(error = %e, "sync: could not apply the peer's state");
                Status::unavailable("sync could not apply the peer's state")
            })?;
        info!(
            imported = applied.imported,
            updated = applied.updated,
            forgotten = applied.forgotten,
            "sync: applied the peer's state"
        );
        Ok(Response::new(to_pb(&offer)))
    }
}

impl Daemon {
    /// Enables sync: memory of `owner` is exchanged with the peer. Done once, at startup.
    ///
    /// # Errors
    /// Already enabled.
    pub fn set_sync_owner(&self, owner: &str) -> Result<(), String> {
        self.sync_owner
            .set(owner.to_owned())
            .map_err(|_| "sync owner already set".to_owned())
    }
}

/// The other Core.
#[derive(Clone)]
pub struct Peer {
    /// Its remote (mTLS) listener.
    pub addr: SocketAddr,
    /// Pinned SHA-256 fingerprint of its certificate, given out of band when pairing.
    pub fingerprint: [u8; 32],
    /// This Core's device identity, paired with the peer as the sync principal.
    pub identity: Arc<jarvis_tls::Identity>,
    /// The sync principal the peer bound to this device.
    pub principal: String,
}

async fn connect(peer: &Peer) -> Result<Channel, String> {
    let cfg =
        jarvis_tls::client_config(&peer.identity, peer.fingerprint).map_err(|e| e.to_string())?;
    let addr = peer.addr;
    Endpoint::try_from("http://jarvis-core:50051")
        .map_err(|e| e.to_string())?
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(120))
        .connect_with_connector(tower::service_fn(move |_| {
            let cfg = cfg.clone();
            async move {
                let tcp = tokio::net::TcpStream::connect(addr).await?;
                let name = rustls::pki_types::ServerName::try_from("jarvis-core")
                    .map_err(std::io::Error::other)?;
                let tls = tokio_rustls::TlsConnector::from(cfg)
                    .connect(name, tcp)
                    .await?;
                Ok::<_, std::io::Error>(hyper_util::rt::TokioIo::new(tls))
            }
        }))
        .await
        .map_err(|e| e.to_string())
}

/// Redeems a pairing code (created on the peer for the sync principal) for this Core's identity; returns the bound principal.
///
/// # Errors
/// The peer is unreachable, the code is wrong or expired, or the pin does not match.
pub async fn pair(peer: &Peer, code: &str) -> Result<String, String> {
    let channel = connect(peer).await?;
    Ok(
        jarvis_contracts::v1::pairing_service_client::PairingServiceClient::new(channel)
            .pair(jarvis_contracts::v1::PairRequest {
                pairing_code: code.trim().to_owned(),
            })
            .await
            .map_err(|e| e.message().to_owned())?
            .into_inner()
            .principal_id,
    )
}

/// One exchange with `peer`: sends this Core's state, merges what comes back.
///
/// # Errors
/// The peer is unreachable, refuses, or the local store fails.
pub async fn exchange_once(daemon: &Arc<Daemon>, peer: &Peer) -> Result<(), String> {
    let owner = daemon
        .sync_owner
        .get()
        .cloned()
        .ok_or("sync is not enabled on this Core")?;
    let channel = connect(peer).await?;
    let mut bundle = to_pb(
        &daemon
            .store
            .sync_snapshot(&owner)
            .await
            .map_err(|e| e.to_string())?,
    );
    bundle.principal_id.clone_from(&peer.principal);
    let reply = SyncServiceClient::new(channel)
        .exchange(bundle)
        .await
        .map_err(|e| e.message().to_owned())?
        .into_inner();
    let snapshot = from_pb(&reply).map_err(str::to_owned)?;
    let applied = daemon
        .store
        .sync_apply(&owner, &snapshot, daemon.clock.now())
        .await
        .map_err(|e| e.to_string())?;
    info!(
        imported = applied.imported,
        updated = applied.updated,
        forgotten = applied.forgotten,
        "sync: merged the peer's state"
    );
    Ok(())
}

/// Exchanges with `peer` every `every` until `shutdown` resolves. A peer that is off is not an error.
pub async fn run(
    daemon: Arc<Daemon>,
    peer: Peer,
    every: Duration,
    shutdown: impl std::future::Future<Output = ()>,
) {
    tokio::pin!(shutdown);
    let mut tick = tokio::time::interval(every);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            () = &mut shutdown => return,
            _ = tick.tick() => {
                if let Err(e) = exchange_once(&daemon, &peer).await {
                    debug!(error = %e, "sync: peer not reachable or refused; will retry");
                }
            }
        }
    }
}
