//! Opt-in remote listener (REQ-DEP-002): TCP + mutually authenticated TLS 1.3, never on by default,
//! never on a wildcard address, bounded concurrent handshakes with a deadline.

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use rustls::ServerConfig;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::server::Connected;
use tracing::{debug, warn};

use crate::tls::fingerprint;

const MAX_HANDSHAKES: usize = 64;
const HANDSHAKE_DEADLINE: Duration = Duration::from_secs(5);

/// Authenticated TLS peer, attached to every request on a remote connection.
#[derive(Clone, Debug)]
pub struct RemoteInfo {
    /// SHA-256 of the client's certificate. Authentic (key possession proven), not yet trusted.
    pub fingerprint: [u8; 32],
}

/// A TLS connection carrying its [`RemoteInfo`].
pub struct TlsConn {
    inner: TlsStream<TcpStream>,
    info: RemoteInfo,
}

impl Connected for TlsConn {
    type ConnectInfo = RemoteInfo;

    fn connect_info(&self) -> Self::ConnectInfo {
        self.info.clone()
    }
}

impl AsyncRead for TlsConn {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for TlsConn {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// Binds the listener, refusing wildcard addresses (no public listening endpoint by default).
pub async fn bind(addr: SocketAddr) -> io::Result<TcpListener> {
    if addr.ip().is_unspecified() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to listen on a wildcard address; bind a specific private interface",
        ));
    }
    TcpListener::bind(addr).await
}

/// Accepts TCP connections, performs the TLS handshake off the accept loop and yields only
/// connections that completed it with a client certificate.
pub fn incoming(
    listener: TcpListener,
    config: Arc<ServerConfig>,
) -> ReceiverStream<io::Result<TlsConn>> {
    let (tx, rx) = mpsc::channel(16);
    let acceptor = TlsAcceptor::from(config);
    let permits = Arc::new(Semaphore::new(MAX_HANDSHAKES));
    tokio::spawn(async move {
        loop {
            let (tcp, peer) = match listener.accept().await {
                Ok(x) => x,
                Err(e) => {
                    warn!(error = %e, "accept failed");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let Ok(permit) = permits.clone().try_acquire_owned() else {
                debug!("handshake limit reached; dropping connection");
                continue;
            };
            let (acceptor, tx) = (acceptor.clone(), tx.clone());
            tokio::spawn(async move {
                let _permit = permit;
                let hs = tokio::time::timeout(HANDSHAKE_DEADLINE, acceptor.accept(tcp)).await;
                let Ok(Ok(tls)) = hs else {
                    debug!(%peer, "tls handshake failed or timed out");
                    return;
                };
                let fp = tls
                    .get_ref()
                    .1
                    .peer_certificates()
                    .and_then(|c| c.first())
                    .map(|c| fingerprint(c.as_ref()));
                let Some(fingerprint) = fp else { return };
                let conn = TlsConn {
                    inner: tls,
                    info: RemoteInfo { fingerprint },
                };
                if tx.send(Ok(conn)).await.is_err() {
                    debug!("server stopped accepting");
                }
            });
        }
    });
    ReceiverStream::new(rx)
}
