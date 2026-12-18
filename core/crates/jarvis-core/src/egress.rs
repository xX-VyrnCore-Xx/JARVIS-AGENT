//! The egress gateway (REQ-PRV-003, REQ-CTX-003, REQ-PRV-005): the only path for data to leave.
//!
//! Every transfer is decided by the pure policy in `jarvis_domain::decide` against the connector
//! registry, audited (destination and outcome only, never the payload), and sent through a
//! [`Transport`]. Redirects are reported and never followed. A destination that is not loopback
//! needs a TLS transport (added with the first real provider in M02); the plain TCP transport here
//! refuses anything else.

use std::sync::Arc;

use jarvis_domain::{BoxFut, DataClass, DenyReason, Verdict, decide};
use jarvis_store::AuditEvent;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::Daemon;

/// What the destination answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// HTTP-like status code (0 when none could be parsed).
    pub status: u16,
    /// A redirect target if the destination asked for one.
    pub redirect_to: Option<String>,
    /// Response body (bounded).
    pub body: Vec<u8>,
}

/// Transport failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    /// This transport may not talk to that destination.
    TlsRequired,
    /// Connection or I/O failure.
    Io,
}

/// Moves bytes to a registered destination.
pub trait Transport: Send + Sync {
    /// Sends `payload` to `host:port` and returns the answer without following redirects.
    fn send<'a>(
        &'a self,
        host: &'a str,
        port: u16,
        payload: &'a [u8],
    ) -> BoxFut<'a, Result<Response, TransportError>>;
}

/// Plain TCP, loopback destinations only.
pub struct LoopbackTcp;

fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

impl Transport for LoopbackTcp {
    fn send<'a>(
        &'a self,
        host: &'a str,
        port: u16,
        payload: &'a [u8],
    ) -> BoxFut<'a, Result<Response, TransportError>> {
        Box::pin(async move {
            if !is_loopback(host) {
                return Err(TransportError::TlsRequired);
            }
            let mut s = TcpStream::connect((host, port))
                .await
                .map_err(|_| TransportError::Io)?;
            s.write_all(payload).await.map_err(|_| TransportError::Io)?;
            s.shutdown().await.map_err(|_| TransportError::Io)?;
            let mut buf = Vec::new();
            s.take(64 * 1024)
                .read_to_end(&mut buf)
                .await
                .map_err(|_| TransportError::Io)?;
            let text = String::from_utf8_lossy(&buf);
            let head = text.split("\r\n\r\n").next().unwrap_or("");
            let status = head
                .split_whitespace()
                .nth(1)
                .and_then(|c| c.parse().ok())
                .unwrap_or(0);
            let redirect_to = head
                .lines()
                .find_map(|l| {
                    l.strip_prefix("Location: ")
                        .or_else(|| l.strip_prefix("location: "))
                })
                .map(str::to_owned);
            let body = text
                .split_once("\r\n\r\n")
                .map_or(Vec::new(), |(_, b)| b.as_bytes().to_vec());
            Ok(Response {
                status,
                redirect_to,
                body,
            })
        })
    }
}

/// Outcome of a successful dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    /// Destination status.
    pub status: u16,
    /// Spans redacted before sending.
    pub redactions: usize,
    /// Response body.
    pub body: Vec<u8>,
}

/// Why `dispatch` did not send (or complete).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EgressError {
    /// Policy refused; nothing left the machine.
    Denied(DenyReason),
    /// The decision could not be recorded or the registry could not be read: fail closed.
    Unavailable,
    /// The transport failed after an allowed decision.
    Transport,
}

/// The gateway.
pub struct Gateway {
    daemon: Arc<Daemon>,
    transport: Arc<dyn Transport>,
}

/// Messages cleared for one destination. Only the gateway can construct it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedMessages {
    messages: Vec<String>,
    /// Spans redacted before approval.
    pub redactions: usize,
}

impl ApprovedMessages {
    /// The redacted contents, same order as submitted.
    #[must_use]
    pub fn messages(&self) -> &[String] {
        &self.messages
    }
}

impl Gateway {
    /// Creates a gateway over `transport`.
    #[must_use]
    pub fn new(daemon: Arc<Daemon>, transport: Arc<dyn Transport>) -> Self {
        Self { daemon, transport }
    }

    /// Classifies, screens, audits and (only if allowed) sends one payload.
    pub async fn dispatch(
        &self,
        host: &str,
        port: u16,
        purpose: &str,
        label: Option<DataClass>,
        payload: &str,
    ) -> Result<Receipt, EgressError> {
        let d = &self.daemon;
        let connector = d
            .store
            .find_connector(host, port)
            .await
            .map_err(|_| EgressError::Unavailable)?;
        let verdict = decide(
            d.egress_allowed(),
            connector.as_ref().map(|c| &c.policy),
            label,
            purpose,
            payload,
        );
        let outcome = match &verdict {
            Verdict::Allow { .. } => "allow",
            Verdict::Deny(r) => r.code(),
        };
        // The decision is recorded BEFORE anything is sent; if it cannot be recorded, nothing is.
        d.store
            .audit(
                &AuditEvent {
                    actor: "core",
                    action: "egress.decision",
                    subject: host,
                    outcome,
                },
                d.clock.now(),
            )
            .await
            .map_err(|_| EgressError::Unavailable)?;
        let Verdict::Allow {
            payload,
            redactions,
        } = verdict
        else {
            d.inc("egress.denied");
            let Verdict::Deny(r) = verdict else {
                return Err(EgressError::Unavailable);
            };
            return Err(EgressError::Denied(r));
        };
        let resp = self
            .transport
            .send(host, port, payload.as_bytes())
            .await
            .map_err(|e| match e {
                TransportError::TlsRequired => EgressError::Denied(DenyReason::TlsRequired),
                TransportError::Io => EgressError::Transport,
            })?;
        if resp.redirect_to.is_some() {
            d.inc("egress.redirect_blocked");
            let _ = d
                .store
                .audit(
                    &AuditEvent {
                        actor: "core",
                        action: "egress.redirect_blocked",
                        subject: host,
                        outcome: "not_followed",
                    },
                    d.clock.now(),
                )
                .await;
            return Err(EgressError::Denied(DenyReason::RedirectBlocked));
        }
        d.inc("egress.sent");
        Ok(Receipt {
            status: resp.status,
            redactions,
            body: resp.body,
        })
    }

    /// Decides and audits a transfer made of several messages that a streaming adapter will send
    /// itself. Same policy and audit as [`Gateway::dispatch`]; the result is the redacted text, the
    /// only form an adapter may put on the wire.
    pub async fn approve_messages(
        &self,
        host: &str,
        port: u16,
        purpose: &str,
        label: Option<DataClass>,
        messages: &[&str],
    ) -> Result<ApprovedMessages, EgressError> {
        approve_on(&self.daemon, host, port, purpose, label, messages).await
    }
}

/// The decision, audit and redaction behind [`Gateway::approve_messages`], usable by any caller
/// that holds the daemon (tool adapters that reach a registered destination themselves).
pub(crate) async fn approve_on(
    d: &Daemon,
    host: &str,
    port: u16,
    purpose: &str,
    label: Option<DataClass>,
    messages: &[&str],
) -> Result<ApprovedMessages, EgressError> {
    let connector = d
        .store
        .find_connector(host, port)
        .await
        .map_err(|_| EgressError::Unavailable)?;
    let joined = messages.join("\n");
    let verdict = decide(
        d.egress_allowed(),
        connector.as_ref().map(|c| &c.policy),
        label,
        purpose,
        &joined,
    );
    let outcome = match &verdict {
        Verdict::Allow { .. } => "allow",
        Verdict::Deny(r) => r.code(),
    };
    d.store
        .audit(
            &AuditEvent {
                actor: "core",
                action: "egress.decision",
                subject: host,
                outcome,
            },
            d.clock.now(),
        )
        .await
        .map_err(|_| EgressError::Unavailable)?;
    match verdict {
        Verdict::Deny(r) => {
            d.inc("egress.denied");
            Err(EgressError::Denied(r))
        }
        Verdict::Allow { .. } => {
            let mut total = 0;
            let mut out = Vec::with_capacity(messages.len());
            for m in messages {
                let (clean, n) = jarvis_domain::redact(m);
                if !jarvis_domain::scan_secrets(&clean).is_empty() {
                    return Err(EgressError::Denied(DenyReason::SecretDetected));
                }
                total += n;
                out.push(clean);
            }
            d.inc("egress.sent");
            Ok(ApprovedMessages {
                messages: out,
                redactions: total,
            })
        }
    }
}
