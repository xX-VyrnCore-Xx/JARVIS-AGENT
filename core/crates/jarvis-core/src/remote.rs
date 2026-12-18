//! Opt-in remote listener (REQ-DEP-002): TCP + mutually authenticated TLS 1.3, never on by default,
//! never on a wildcard address, bounded concurrent handshakes with a deadline.

use std::io;
use std::net::{IpAddr, SocketAddr};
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

/// True for addresses that are not reachable from the public internet: loopback, private ranges, link-local,
/// Tailscale's carrier-grade NAT range 100.64.0.0/10 and the IPv6 unique-local range (which holds the tailnet's fd7a:115c:a1e0::/48).
#[must_use]
pub fn is_private_listen_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || (o[0] == 100 && (64..=127).contains(&o[1]))
        }
        IpAddr::V6(v) => {
            v.is_loopback()
                || (v.segments()[0] & 0xfe00) == 0xfc00
                || (v.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// The tailnet IPv4 address (100.64.0.0/10) among the lines `tailscale ip -4` printed, if any.
#[must_use]
pub fn parse_tailnet_ip(output: &str) -> Option<std::net::Ipv4Addr> {
    output
        .lines()
        .filter_map(|l| l.trim().parse::<std::net::Ipv4Addr>().ok())
        .find(|v| {
            let o = v.octets();
            o[0] == 100 && (64..=127).contains(&o[1])
        })
}

/// Asks the local Tailscale client for this machine's tailnet address (`tailscale ip -4`). Nothing is contacted over the
/// network and no key is read: the command only prints the address of an interface that already exists.
pub fn detect_tailscale_ip() -> Result<IpAddr, String> {
    const CANDIDATES: [&str; 4] = [
        "tailscale",
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        "/usr/local/bin/tailscale",
        "C:\\Program Files\\Tailscale\\tailscale.exe",
    ];
    for exe in CANDIDATES {
        let Ok(out) = std::process::Command::new(exe).args(["ip", "-4"]).output() else {
            continue;
        };
        if out.status.success()
            && let Some(ip) = parse_tailnet_ip(&String::from_utf8_lossy(&out.stdout))
        {
            return Ok(IpAddr::V4(ip));
        }
    }
    Err("Tailscale non trovato o non connesso: avvia Tailscale e accedi alla tailnet, oppure indica un indirizzo con --remote-listen ip:porta".into())
}

/// Binds the listener, refusing wildcard addresses and publicly routable ones (no public listening endpoint, ever).
pub async fn bind(addr: SocketAddr) -> io::Result<TcpListener> {
    if addr.ip().is_unspecified() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to listen on a wildcard address; bind a specific private interface",
        ));
    }
    if !is_private_listen_ip(addr.ip()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to listen on a publicly routable address; use a loopback, private or Tailscale (100.64.0.0/10) address",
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_non_public_addresses_may_be_listened_on() {
        for ok in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.9",
            "192.168.1.5",
            "100.64.0.1",
            "100.101.102.103",
            "100.127.255.254",
            "169.254.1.1",
            "::1",
            "fd7a:115c:a1e0::1",
            "fe80::1",
        ] {
            assert!(
                is_private_listen_ip(ok.parse().unwrap()),
                "{ok} must be allowed"
            );
        }
        for bad in [
            "8.8.8.8",
            "100.63.255.255",
            "100.128.0.1",
            "172.32.0.1",
            "192.169.0.1",
            "2001:4860:4860::8888",
            "fb00::1",
        ] {
            assert!(
                !is_private_listen_ip(bad.parse().unwrap()),
                "{bad} must be refused"
            );
        }
    }

    #[test]
    fn the_tailnet_address_is_taken_from_the_client_output_and_nothing_else() {
        assert_eq!(
            parse_tailnet_ip("100.101.102.103\n"),
            Some("100.101.102.103".parse().unwrap())
        );
        assert_eq!(
            parse_tailnet_ip("fd7a:115c:a1e0::1\n100.64.0.7\n"),
            Some("100.64.0.7".parse().unwrap())
        );
        assert_eq!(parse_tailnet_ip("192.168.1.2\n8.8.8.8\n"), None);
        assert_eq!(parse_tailnet_ip("not an address; rm -rf /"), None);
        assert_eq!(parse_tailnet_ip(""), None);
    }
}
