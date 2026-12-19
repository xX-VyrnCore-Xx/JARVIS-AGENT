//! Minimal HTTP/1.1 + SSE client for OpenAI-compatible chat endpoints (NIM, llama.cpp server).
//!
//! It exists because the gateway needs partial chunks, cancellation and strict limits: bounded
//! headers and lines, no redirects, `Connection: close`, TLS (rustls, Mozilla roots) for anything
//! that is not loopback. The API key is only ever written to the request header.

use std::sync::Arc;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

const MAX_HEADER: usize = 16 * 1024;
const MAX_LINE: usize = 256 * 1024;

/// A connected byte stream.
pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// Where and how to reach a provider.
#[derive(Clone)]
pub struct Endpoint {
    /// Exact lowercase host.
    pub host: String,
    /// Port.
    pub port: u16,
    /// Request path, e.g. `/v1/chat/completions`.
    pub path: String,
    /// TLS (required for every non-loopback host).
    pub tls: bool,
    /// Bearer key; never logged or serialised.
    pub api_key: Option<String>,
}

impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Endpoint")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("path", &self.path)
            .field("tls", &self.tls)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// HTTP failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    /// Could not connect or the connection broke.
    Io,
    /// The peer sent something that is not valid HTTP.
    Protocol,
    /// A non-loopback host without TLS.
    TlsRequired,
}

/// Response head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    /// Status code.
    pub status: u16,
    /// Retry-After in milliseconds when given as seconds.
    pub retry_after_ms: Option<u64>,
    /// Redirect target (never followed).
    pub location: Option<String>,
}

fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

#[allow(deprecated)] // same provider choice as the mTLS listener
fn tls_config() -> Result<Arc<rustls::ClientConfig>, HttpError> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| HttpError::Io)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

async fn connect(ep: &Endpoint) -> Result<Box<dyn Io>, HttpError> {
    if !ep.tls && !is_loopback(&ep.host) {
        return Err(HttpError::TlsRequired);
    }
    let tcp = TcpStream::connect((ep.host.as_str(), ep.port))
        .await
        .map_err(|_| HttpError::Io)?;
    if !ep.tls {
        return Ok(Box::new(tcp));
    }
    let name = rustls::pki_types::ServerName::try_from(ep.host.clone())
        .map_err(|_| HttpError::Protocol)?;
    let s = tokio_rustls::TlsConnector::from(tls_config()?)
        .connect(name, tcp)
        .await
        .map_err(|_| HttpError::Io)?;
    Ok(Box::new(s))
}

enum Body {
    Chunked,
    Length,
    Close,
}

/// An open response: head plus an incremental body reader.
pub struct Response {
    /// Parsed head.
    pub head: Head,
    rd: BufReader<Box<dyn Io>>,
    body: Body,
    left: u64,
    done: bool,
}

/// POSTs `json` and returns as soon as the head has arrived.
pub async fn post_json(ep: &Endpoint, json: &str) -> Result<Response, HttpError> {
    post(ep, "application/json", "text/event-stream", json).await
}

/// POSTs a form (`application/x-www-form-urlencoded`) and reads the whole body, at most `limit`
/// bytes. Returns status, body text and the `Retry-After` hint. Used for OAuth token calls.
pub async fn post_form(
    ep: &Endpoint,
    form: &str,
    limit: usize,
) -> Result<(u16, String, Option<u64>), HttpError> {
    let mut r = post(
        ep,
        "application/x-www-form-urlencoded",
        "application/json",
        form,
    )
    .await?;
    let mut body = Vec::new();
    while let Some(chunk) = r.next_chunk().await? {
        body.extend_from_slice(&chunk);
        if body.len() > limit {
            return Err(HttpError::Protocol);
        }
    }
    Ok((
        r.head.status,
        String::from_utf8_lossy(&body).into_owned(),
        r.head.retry_after_ms,
    ))
}

/// POSTs `json` and reads the whole JSON answer, at most `limit` bytes. Returns status and body text. Used for the
/// Telegram Bot API (the secret is part of the path there, so an `Endpoint` for it must never be logged).
pub async fn post_json_text(
    ep: &Endpoint,
    json: &str,
    limit: usize,
) -> Result<(u16, String), HttpError> {
    let mut r = post(ep, "application/json", "application/json", json).await?;
    let mut body = Vec::new();
    while let Some(chunk) = r.next_chunk().await? {
        body.extend_from_slice(&chunk);
        if body.len() > limit {
            return Err(HttpError::Protocol);
        }
    }
    Ok((r.head.status, String::from_utf8_lossy(&body).into_owned()))
}

/// GETs and reads the whole body, at most `limit` bytes; the endpoint's `api_key` is sent as a bearer token.
/// Returns status and body text. Used for the owner's read-only provider calls.
pub async fn get_text(ep: &Endpoint, limit: usize) -> Result<(u16, String), HttpError> {
    let mut r = send(ep, "GET", None, "application/json", "").await?;
    let mut body = Vec::new();
    while let Some(chunk) = r.next_chunk().await? {
        body.extend_from_slice(&chunk);
        if body.len() > limit {
            return Err(HttpError::Protocol);
        }
    }
    Ok((r.head.status, String::from_utf8_lossy(&body).into_owned()))
}

/// Sends `method` (GET, POST, PATCH) with an optional JSON body and reads the whole answer, at most `limit` bytes. The
/// endpoint's `api_key` is sent as a bearer token and the answer is requested as GitHub's JSON media type. Used for the
/// GitHub connector (ADR-045).
pub async fn request_text(
    ep: &Endpoint,
    method: &str,
    json: Option<&str>,
    limit: usize,
) -> Result<(u16, String), HttpError> {
    request_with(ep, method, "application/vnd.github+json", json, limit).await
}

/// Like [`request_text`] for any provider: the caller names the media type it accepts.
pub async fn request_with(
    ep: &Endpoint,
    method: &str,
    accept: &str,
    json: Option<&str>,
    limit: usize,
) -> Result<(u16, String), HttpError> {
    let mut r = send(
        ep,
        method,
        json.map(|_| "application/json"),
        accept,
        json.unwrap_or(""),
    )
    .await?;
    let mut body = Vec::new();
    while let Some(chunk) = r.next_chunk().await? {
        body.extend_from_slice(&chunk);
        if body.len() > limit {
            return Err(HttpError::Protocol);
        }
    }
    Ok((r.head.status, String::from_utf8_lossy(&body).into_owned()))
}

async fn post(
    ep: &Endpoint,
    content_type: &str,
    accept: &str,
    json: &str,
) -> Result<Response, HttpError> {
    send(ep, "POST", Some(content_type), accept, json).await
}

async fn send(
    ep: &Endpoint,
    method: &str,
    content_type: Option<&str>,
    accept: &str,
    json: &str,
) -> Result<Response, HttpError> {
    let mut io = connect(ep).await?;
    if ep.path.contains(['\r', '\n', ' ']) {
        return Err(HttpError::Protocol);
    }
    let mut req = format!(
        "{method} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: JARVIS\r\nAccept: {accept}\r\nConnection: close\r\n",
        ep.path, ep.host
    );
    if accept.starts_with("application/vnd.github") {
        req.push_str("X-GitHub-Api-Version: 2022-11-28\r\n");
    }
    if let Some(ct) = content_type {
        req.push_str(&format!(
            "Content-Type: {ct}\r\nContent-Length: {}\r\n",
            json.len()
        ));
    }
    if let Some(k) = &ep.api_key {
        if k.contains(['\r', '\n']) {
            return Err(HttpError::Protocol);
        }
        req.push_str("Authorization: Bearer ");
        req.push_str(k);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");
    io.write_all(req.as_bytes())
        .await
        .map_err(|_| HttpError::Io)?;
    io.write_all(json.as_bytes())
        .await
        .map_err(|_| HttpError::Io)?;
    io.flush().await.map_err(|_| HttpError::Io)?;
    let mut rd = BufReader::new(io);
    let mut head_bytes = Vec::new();
    loop {
        let mut line = Vec::new();
        let n = (&mut rd)
            .take(MAX_HEADER as u64)
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| HttpError::Io)?;
        if n == 0 {
            return Err(HttpError::Protocol);
        }
        head_bytes.extend_from_slice(&line);
        if head_bytes.len() > MAX_HEADER {
            return Err(HttpError::Protocol);
        }
        if line == b"\r\n" || line == b"\n" {
            break;
        }
    }
    let text = String::from_utf8_lossy(&head_bytes).into_owned();
    let mut lines = text.lines();
    let status: u16 = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
        .ok_or(HttpError::Protocol)?;
    let (mut retry_after_ms, mut location, mut body, mut left) = (None, None, Body::Close, 0u64);
    for l in lines {
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        match k.as_str() {
            "retry-after" => retry_after_ms = v.parse::<u64>().ok().map(|s| s.saturating_mul(1000)),
            "location" => location = Some(v.to_owned()),
            "transfer-encoding" if v.to_ascii_lowercase().contains("chunked") => {
                body = Body::Chunked
            }
            "content-length" if !matches!(body, Body::Chunked) => {
                left = v.parse().map_err(|_| HttpError::Protocol)?;
                body = Body::Length;
            }
            _ => {}
        }
    }
    Ok(Response {
        head: Head {
            status,
            retry_after_ms,
            location,
        },
        rd,
        body,
        left,
        done: false,
    })
}

impl Response {
    /// Next piece of the body; `Ok(None)` is a clean end. A broken stream is an error, so a
    /// truncated body is never mistaken for a complete one.
    pub async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, HttpError> {
        if self.done {
            return Ok(None);
        }
        match self.body {
            Body::Chunked => {
                let mut line = String::new();
                let n = (&mut self.rd)
                    .take(64)
                    .read_line(&mut line)
                    .await
                    .map_err(|_| HttpError::Io)?;
                if n == 0 {
                    return Err(HttpError::Io);
                }
                let size = u64::from_str_radix(line.trim().split(';').next().unwrap_or(""), 16)
                    .map_err(|_| HttpError::Protocol)?;
                if size == 0 {
                    self.done = true;
                    return Ok(None);
                }
                if size > MAX_LINE as u64 {
                    return Err(HttpError::Protocol);
                }
                let mut buf = vec![0u8; usize::try_from(size).map_err(|_| HttpError::Protocol)?];
                self.rd
                    .read_exact(&mut buf)
                    .await
                    .map_err(|_| HttpError::Io)?;
                let mut crlf = [0u8; 2];
                self.rd
                    .read_exact(&mut crlf)
                    .await
                    .map_err(|_| HttpError::Io)?;
                Ok(Some(buf))
            }
            Body::Length => {
                if self.left == 0 {
                    self.done = true;
                    return Ok(None);
                }
                let mut buf = vec![0u8; usize::try_from(self.left.min(8192)).unwrap_or(8192)];
                let n = self.rd.read(&mut buf).await.map_err(|_| HttpError::Io)?;
                if n == 0 {
                    return Err(HttpError::Io);
                }
                buf.truncate(n);
                self.left -= n as u64;
                Ok(Some(buf))
            }
            Body::Close => {
                let mut buf = vec![0u8; 8192];
                let n = self.rd.read(&mut buf).await.map_err(|_| HttpError::Io)?;
                if n == 0 {
                    self.done = true;
                    return Ok(None);
                }
                buf.truncate(n);
                Ok(Some(buf))
            }
        }
    }
}

/// Incremental SSE splitter: feed bytes, get complete `data:` payloads.
#[derive(Default)]
pub struct Sse {
    buf: Vec<u8>,
}

impl Sse {
    /// Adds bytes and returns every complete `data` payload now available.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<String>, HttpError> {
        self.buf.extend_from_slice(bytes);
        if self.buf.len() > MAX_LINE {
            return Err(HttpError::Protocol);
        }
        let mut out = Vec::new();
        while let Some(i) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=i).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']);
            if let Some(d) = line.strip_prefix("data:") {
                out.push(d.trim_start().to_owned());
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn sse_splits_across_arbitrary_boundaries_and_ignores_other_fields() {
        let mut s = Sse::default();
        let mut got = Vec::new();
        for part in ["da", "ta: {\"a\":1}\n\nevent: x\nda", "ta:[DONE]\r\n"] {
            got.extend(s.feed(part.as_bytes()).unwrap());
        }
        assert_eq!(got, ["{\"a\":1}", "[DONE]"]);
        assert!(
            Sse::default().feed(&vec![b'x'; MAX_LINE + 1]).is_err(),
            "unbounded line is refused"
        );
    }

    #[test]
    fn debug_never_shows_the_key() {
        let e = Endpoint {
            host: "h".into(),
            port: 1,
            path: "/".into(),
            tls: false,
            api_key: Some("nvapi-SECRETSECRETSECRET".into()),
        };
        assert!(!format!("{e:?}").contains("SECRET"));
    }
}
