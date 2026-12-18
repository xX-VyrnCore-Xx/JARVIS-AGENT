//! Client side of the Core's remote listener for clients written in Rust (the Meta Quest 3 extension, ADR-043).
//!
//! It does what the Windows client's transport does and nothing more: open a mutually authenticated TLS 1.3 channel that pins
//! the Core's certificate fingerprint, redeem a one-time pairing code, and read the Core's facts. It sends no command and
//! approves nothing: a headset is read-only (conflict C-016). A fact it cannot read is returned as an error, never as zero.

use std::net::SocketAddr;
use std::time::Duration;

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::pairing_service_client::PairingServiceClient;
use jarvis_contracts::v1::system_service_client::SystemServiceClient;
use jarvis_contracts::v1::{OverviewRequest, PairRequest};
use jarvis_tls::{Identity, TlsError, client_config};
use rustls::pki_types::ServerName;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

/// Why a call failed.
#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    /// The device identity or pin could not be used.
    #[error("tls: {0}")]
    Tls(#[from] TlsError),
    /// The channel could not be opened (unreachable, wrong pinned fingerprint, refused handshake).
    #[error("connect: {0}")]
    Connect(String),
    /// The Core refused or failed the call.
    #[error("core: {0}")]
    Status(#[from] tonic::Status),
}

/// What the headset shows about the Core. Every field comes from the Core's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreFacts {
    /// Core version.
    pub version: String,
    /// Seconds since the Core started.
    pub uptime_secs: u64,
    /// Whether the database answered.
    pub database_ok: bool,
    /// Approvals waiting for the owner (read-only here: approval stays on the Mac).
    pub pending_approvals: u32,
    /// Active goals.
    pub goals_active: u32,
    /// Whether a language model is configured.
    pub inference_configured: bool,
    /// The configured model id, empty when none.
    pub model: String,
    /// The owner's autonomy kill switch is on.
    pub autonomy_suspended: bool,
}

/// Opens the channel. `pin` is the Core's certificate fingerprint, given out of band with the pairing code.
pub async fn connect(
    addr: SocketAddr,
    device: &Identity,
    pin: [u8; 32],
) -> Result<Channel, LinkError> {
    let cfg = client_config(device, pin)?;
    Endpoint::try_from("http://jarvis-core:50051")
        .map_err(|e| LinkError::Connect(e.to_string()))?
        .connect_timeout(Duration::from_secs(10))
        .connect_with_connector(service_fn(move |_| {
            let cfg = cfg.clone();
            async move {
                let tcp = TcpStream::connect(addr).await?;
                let name = ServerName::try_from("jarvis-core").map_err(std::io::Error::other)?;
                let tls = TlsConnector::from(cfg).connect(name, tcp).await?;
                Ok::<_, std::io::Error>(TokioIo::new(tls))
            }
        }))
        .await
        .map_err(|e| LinkError::Connect(e.to_string()))
}

/// Redeems a one-time pairing code and returns the principal id the Core bound to this device.
pub async fn pair(channel: Channel, code: &str) -> Result<String, LinkError> {
    Ok(PairingServiceClient::new(channel)
        .pair(PairRequest {
            pairing_code: code.trim().to_owned(),
        })
        .await?
        .into_inner()
        .principal_id)
}

/// Reads the Core's facts.
pub async fn facts(channel: Channel) -> Result<CoreFacts, LinkError> {
    let r = SystemServiceClient::new(channel)
        .overview(OverviewRequest {})
        .await?
        .into_inner();
    let e = r.engine.unwrap_or_default();
    let (configured, model) = r
        .inference
        .map(|i| (i.configured, i.model_id))
        .unwrap_or_default();
    Ok(CoreFacts {
        version: e.version,
        uptime_secs: e.uptime_secs,
        database_ok: e.database_ok,
        pending_approvals: r.pending_approvals,
        goals_active: e.goals_active,
        inference_configured: configured,
        model,
        autonomy_suspended: e.autonomy_suspended,
    })
}
