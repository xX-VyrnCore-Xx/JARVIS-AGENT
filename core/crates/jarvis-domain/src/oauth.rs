//! Connector manifests, strict Desktop OAuth import, PKCE and callback handling, failure
//! classification and the connector lifecycle (REQ-INTG-001, REQ-INTG-002, REQ-INTG-005,
//! REQ-GOOG-101..104, REQ-CONN-003). Pure logic: no network, no clock, no randomness; callers pass
//! them in. Secrets are never printed: `Debug` redacts them.

use std::collections::{HashMap, VecDeque};

use sha2::{Digest, Sha256};

/// The only authorization endpoint a Google Desktop client may name.
pub const GOOGLE_AUTH_URI: &str = "https://accounts.google.com/o/oauth2/v2/auth";
/// The only token endpoint a Google Desktop client may name.
pub const GOOGLE_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_AUTH_URI_LEGACY: &str = "https://accounts.google.com/o/oauth2/auth";

// ---------------------------------------------------------------- connector manifest

/// One operation a connector may perform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    /// Stable id (`gmail.messages.list`).
    pub name: &'static str,
    /// OAuth scope it needs.
    pub scope: &'static str,
    /// Host it calls.
    pub host: &'static str,
    /// Path prefix it may call.
    pub path_prefix: &'static str,
    /// Changes something at the provider.
    pub write: bool,
    /// Classification of what it returns (`sensitive` for mail and calendar).
    pub data_class: &'static str,
}

/// What a connector declares before it can be activated (REQ-INTG-001).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectorManifest {
    /// Provider id.
    pub provider: &'static str,
    /// Manifest version.
    pub version: &'static str,
    /// Authentication method.
    pub auth_method: &'static str,
    /// Every scope the connector may ever request.
    pub scopes: &'static [&'static str],
    /// Operations.
    pub operations: &'static [Operation],
    /// Requests per minute the Core will not exceed.
    pub rate_limit_per_min: u32,
    /// How the connector is verified (`read smoke test`).
    pub verification: &'static str,
}

/// Why a call is blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Blocked {
    /// The operation is not in the manifest.
    #[error("unknown operation")]
    UnknownOperation,
    /// The host or path is not the one the operation declares.
    #[error("endpoint is not declared for this operation")]
    UnknownEndpoint,
    /// The scope was never granted.
    #[error("scope was not granted")]
    ScopeNotGranted,
}

/// Google read-only connector: Gmail and Calendar reads, one write kept separate so it can be
/// denied on its own (AT-GOOG-103).
pub static GOOGLE: ConnectorManifest = ConnectorManifest {
    provider: "google",
    version: "1",
    auth_method: "oauth2-desktop-pkce",
    scopes: &[
        "openid",
        "https://www.googleapis.com/auth/gmail.readonly",
        "https://www.googleapis.com/auth/calendar.readonly",
        "https://www.googleapis.com/auth/calendar.events",
        "https://www.googleapis.com/auth/gmail.compose",
    ],
    operations: &[
        Operation {
            name: "gmail.messages.list",
            scope: "https://www.googleapis.com/auth/gmail.readonly",
            host: "gmail.googleapis.com",
            path_prefix: "/gmail/v1/users/me/messages",
            write: false,
            data_class: "sensitive",
        },
        Operation {
            name: "calendar.events.list",
            scope: "https://www.googleapis.com/auth/calendar.readonly",
            host: "www.googleapis.com",
            path_prefix: "/calendar/v3/calendars/primary/events",
            write: false,
            data_class: "sensitive",
        },
        Operation {
            name: "gmail.drafts.create",
            scope: "https://www.googleapis.com/auth/gmail.compose",
            host: "gmail.googleapis.com",
            path_prefix: "/gmail/v1/users/me/drafts",
            write: true,
            data_class: "sensitive",
        },
        Operation {
            name: "calendar.events.insert",
            scope: "https://www.googleapis.com/auth/calendar.events",
            host: "www.googleapis.com",
            path_prefix: "/calendar/v3/calendars/primary/events",
            write: true,
            data_class: "sensitive",
        },
        Operation {
            name: "calendar.events.update",
            scope: "https://www.googleapis.com/auth/calendar.events",
            host: "www.googleapis.com",
            path_prefix: "/calendar/v3/calendars/primary/events",
            write: true,
            data_class: "sensitive",
        },
        Operation {
            name: "calendar.events.delete",
            scope: "https://www.googleapis.com/auth/calendar.events",
            host: "www.googleapis.com",
            path_prefix: "/calendar/v3/calendars/primary/events",
            write: true,
            data_class: "sensitive",
        },
    ],
    rate_limit_per_min: 60,
    verification: "authenticated read smoke test on a test account",
};

impl ConnectorManifest {
    /// Checks one call against the manifest and the scopes actually granted. Unknown endpoints and
    /// scopes are blocked before anything is sent (AT-INTG-001).
    pub fn check_call(
        &self,
        op: &str,
        host: &str,
        path: &str,
        granted: &[String],
    ) -> Result<&Operation, Blocked> {
        let o = self
            .operations
            .iter()
            .find(|o| o.name == op)
            .ok_or(Blocked::UnknownOperation)?;
        if !self.scopes.contains(&o.scope) {
            return Err(Blocked::ScopeNotGranted);
        }
        if o.host != host || !path.starts_with(o.path_prefix) || path.contains("..") {
            return Err(Blocked::UnknownEndpoint);
        }
        if !granted.iter().any(|g| g == o.scope) {
            return Err(Blocked::ScopeNotGranted);
        }
        Ok(o)
    }

    /// Operations the granted scopes allow; the rest must not be offered (REQ-GOOG-103).
    #[must_use]
    pub fn available(&self, granted: &[String]) -> Vec<&'static str> {
        self.operations
            .iter()
            .filter(|o| granted.iter().any(|g| g == o.scope))
            .map(|o| o.name)
            .collect()
    }
}

/// Outcome of comparing requested and granted scopes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reconciled {
    /// Granted scopes the manifest knows.
    pub granted: Vec<String>,
    /// Requested but not granted.
    pub missing: Vec<String>,
    /// Granted scopes the manifest never declared (dropped, never used).
    pub unexpected: Vec<String>,
    /// Some requested scope is missing.
    pub partial: bool,
}

/// Reconciles what was asked with what the provider says was granted.
#[must_use]
pub fn reconcile(
    manifest: &ConnectorManifest,
    requested: &[String],
    granted_raw: &str,
) -> Reconciled {
    let got: Vec<&str> = granted_raw.split_whitespace().collect();
    let known = |s: &&str| manifest.scopes.contains(s);
    let granted: Vec<String> = got
        .iter()
        .filter(|s| known(s))
        .map(|s| (*s).to_owned())
        .collect();
    let unexpected = got
        .iter()
        .filter(|s| !known(s))
        .map(|s| (*s).to_owned())
        .collect();
    let missing: Vec<String> = requested
        .iter()
        .filter(|r| !got.contains(&r.as_str()))
        .cloned()
        .collect();
    Reconciled {
        partial: !missing.is_empty(),
        granted,
        missing,
        unexpected,
    }
}

// ---------------------------------------------------------------- desktop client import

/// A validated Google Desktop OAuth client. `Debug` never shows the secret.
#[derive(Clone, PartialEq, Eq)]
pub struct DesktopClient {
    /// Client id.
    pub client_id: String,
    /// Client secret (Google issues one to Desktop clients; it is not confidential in the usual sense but is still never logged).
    pub client_secret: String,
    /// Project id, when present.
    pub project_id: Option<String>,
}

impl std::fmt::Debug for DesktopClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopClient")
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .finish()
    }
}

/// Why an import was refused. Messages never echo the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    /// Larger than 8 KiB.
    #[error("file is too large")]
    TooLarge,
    /// Not JSON or not the expected shape.
    #[error("not a valid OAuth client file")]
    Malformed,
    /// A web-application client.
    #[error("this is a web-application client; a Desktop client is required")]
    WebClient,
    /// A service-account key.
    #[error("this is a service-account key; a Desktop client is required")]
    ServiceAccount,
    /// A required field is missing or has the wrong shape.
    #[error("a required field is missing or invalid")]
    BadField,
    /// An endpoint is not Google's.
    #[error("an endpoint is not the official Google endpoint")]
    HostInjection,
    /// A redirect URI is not a loopback address.
    #[error("redirect URIs must be loopback addresses")]
    BadRedirect,
}

/// Structural validation of a Desktop OAuth client JSON. It does not contact Google: live
/// validation is a separate step (REQ-GOOG-101).
pub fn parse_desktop_client(json: &str) -> Result<DesktopClient, ImportError> {
    if json.len() > 8 * 1024 {
        return Err(ImportError::TooLarge);
    }
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| ImportError::Malformed)?;
    let obj = v.as_object().ok_or(ImportError::Malformed)?;
    if obj.get("type").and_then(|t| t.as_str()) == Some("service_account")
        || obj.contains_key("private_key")
    {
        return Err(ImportError::ServiceAccount);
    }
    if obj.contains_key("web") {
        return Err(ImportError::WebClient);
    }
    if obj.len() != 1 {
        return Err(ImportError::Malformed);
    }
    let c = obj
        .get("installed")
        .and_then(|c| c.as_object())
        .ok_or(ImportError::Malformed)?;
    let text = |k: &str| {
        c.get(k)
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty() && s.len() <= 256 && !s.contains(char::is_control))
    };
    let client_id = text("client_id").ok_or(ImportError::BadField)?;
    let client_secret = text("client_secret").ok_or(ImportError::BadField)?;
    if !client_id.ends_with(".apps.googleusercontent.com")
        || client_id.contains(char::is_whitespace)
    {
        return Err(ImportError::BadField);
    }
    for (k, ok) in [
        ("auth_uri", [GOOGLE_AUTH_URI, GOOGLE_AUTH_URI_LEGACY]),
        ("token_uri", [GOOGLE_TOKEN_URI, GOOGLE_TOKEN_URI]),
    ] {
        if let Some(u) = c.get(k) {
            if !u.as_str().is_some_and(|u| ok.contains(&u)) {
                return Err(ImportError::HostInjection);
            }
        } else if k == "token_uri" {
            return Err(ImportError::BadField);
        }
    }
    if let Some(r) = c.get("redirect_uris") {
        let list = r.as_array().ok_or(ImportError::BadRedirect)?;
        if list.is_empty() || !list.iter().all(|u| u.as_str().is_some_and(is_loopback_uri)) {
            return Err(ImportError::BadRedirect);
        }
    }
    Ok(DesktopClient {
        client_id: client_id.to_owned(),
        client_secret: client_secret.to_owned(),
        project_id: text("project_id").map(str::to_owned),
    })
}

fn is_loopback_uri(u: &str) -> bool {
    ["http://localhost", "http://127.0.0.1", "http://[::1]"]
        .iter()
        .any(|p| {
            u == *p
                || u.strip_prefix(p)
                    .is_some_and(|r| r.starts_with(':') || r.starts_with('/'))
        })
}

// ---------------------------------------------------------------- PKCE and authorization URL

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Base64url without padding.
#[must_use]
pub fn b64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for ch in bytes.chunks(3) {
        let n = (u32::from(ch[0]) << 16)
            | (u32::from(*ch.get(1).unwrap_or(&0)) << 8)
            | u32::from(*ch.get(2).unwrap_or(&0));
        for i in 0..=ch.len() {
            out.push(char::from(B64[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

/// PKCE pair (S256).
#[derive(Clone, PartialEq, Eq)]
pub struct Pkce {
    /// The secret kept by the Core.
    pub verifier: String,
    /// `base64url(sha256(verifier))`, sent to the provider.
    pub challenge: String,
}

impl std::fmt::Debug for Pkce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pkce")
            .field("verifier", &"<redacted>")
            .finish()
    }
}

impl Pkce {
    /// Builds a pair from 32 random bytes (the caller supplies them from the OS).
    #[must_use]
    pub fn from_random(random: &[u8; 32]) -> Self {
        let verifier = b64url(random);
        let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
        Self {
            verifier,
            challenge,
        }
    }
}

fn pct(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            o.push(char::from(b));
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// `application/x-www-form-urlencoded` body for the token endpoint.
#[must_use]
pub fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", pct(k), pct(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn unpct(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(h, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// The authorization URL for the system browser: code flow, S256, state, loopback redirect.
#[must_use]
pub fn authorization_url(
    client: &DesktopClient,
    scopes: &[String],
    state: &str,
    challenge: &str,
    redirect_uri: &str,
) -> String {
    format!(
        "{GOOGLE_AUTH_URI}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256&access_type=offline&prompt=consent",
        pct(&client.client_id),
        pct(redirect_uri),
        pct(&scopes.join(" ")),
        pct(state),
        pct(challenge),
    )
}

/// What came back on the loopback redirect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Callback {
    /// Authorization code and the state it belongs to.
    Code {
        /// Code.
        code: String,
        /// State.
        state: String,
    },
    /// The owner refused (or the provider reported an error).
    Denied {
        /// State, when present.
        state: Option<String>,
    },
    /// Neither.
    Invalid,
}

/// Parses the query string of the redirect request.
#[must_use]
pub fn parse_callback(query: &str) -> Callback {
    let mut m: HashMap<String, String> = HashMap::new();
    for kv in query.split('&') {
        if let Some((k, v)) = kv.split_once('=')
            && let (Some(k), Some(v)) = (unpct(k), unpct(v))
        {
            m.entry(k).or_insert(v);
        }
    }
    if m.contains_key("error") {
        return Callback::Denied {
            state: m.remove("state"),
        };
    }
    match (m.remove("code"), m.remove("state")) {
        (Some(code), Some(state)) if !code.is_empty() && !state.is_empty() => {
            Callback::Code { code, state }
        }
        _ => Callback::Invalid,
    }
}

/// Why a callback was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CallbackError {
    /// The state is unknown (forged, or from another session).
    #[error("state does not match a pending authorization")]
    StateMismatch,
    /// The state was already used.
    #[error("this authorization was already completed")]
    Replay,
    /// The pending authorization is older than five minutes.
    #[error("the authorization expired")]
    Expired,
    /// The owner denied consent.
    #[error("consent was denied")]
    Denied,
    /// The request was not a valid callback.
    #[error("not a valid callback")]
    Invalid,
}

/// A started authorization.
#[derive(Debug, Clone)]
pub struct Pending {
    /// PKCE verifier to redeem the code.
    pub verifier: String,
    /// Redirect URI used (must be repeated at token exchange).
    pub redirect_uri: String,
    /// Scopes asked.
    pub scopes: Vec<String>,
    /// When it started (Unix seconds).
    pub started: i64,
}

/// Pending authorizations: one-time, short-lived, bounded.
#[derive(Debug, Default)]
pub struct Pendings {
    open: HashMap<String, Pending>,
    used: VecDeque<String>,
}

const PENDING_TTL: i64 = 300;
const MAX_PENDING: usize = 16;

impl Pendings {
    /// Registers an authorization under `state`.
    pub fn start(&mut self, state: String, p: Pending, now: i64) {
        self.open.retain(|_, v| now - v.started <= PENDING_TTL);
        if self.open.len() >= MAX_PENDING
            && let Some(oldest) = self
                .open
                .iter()
                .min_by_key(|(_, v)| v.started)
                .map(|(k, _)| k.clone())
        {
            self.open.remove(&oldest);
        }
        self.open.insert(state, p);
    }

    /// Consumes the callback: success returns the pending authorization and the code. A state works once.
    pub fn complete(
        &mut self,
        cb: &Callback,
        now: i64,
    ) -> Result<(Pending, String), CallbackError> {
        let state = match cb {
            Callback::Code { state, .. } => state.as_str(),
            Callback::Denied { state } => {
                if let Some(s) = state {
                    self.open.remove(s);
                }
                return Err(CallbackError::Denied);
            }
            Callback::Invalid => return Err(CallbackError::Invalid),
        };
        let Some(p) = self.open.remove(state) else {
            return Err(if self.used.iter().any(|u| u == state) {
                CallbackError::Replay
            } else {
                CallbackError::StateMismatch
            });
        };
        self.used.push_back(state.to_owned());
        while self.used.len() > 64 {
            self.used.pop_front();
        }
        if now - p.started > PENDING_TTL {
            return Err(CallbackError::Expired);
        }
        let Callback::Code { code, .. } = cb else {
            return Err(CallbackError::Invalid);
        };
        Ok((p, code.clone()))
    }
}

// ---------------------------------------------------------------- tokens and failures

/// Tokens from the provider. `Debug` redacts them.
#[derive(Clone, PartialEq, Eq)]
pub struct TokenSet {
    /// Short-lived access token.
    pub access_token: String,
    /// Long-lived refresh token (absent on a refresh response).
    pub refresh_token: Option<String>,
    /// Seconds until the access token expires.
    pub expires_in: i64,
    /// Space-separated scopes actually granted.
    pub scope: String,
}

impl std::fmt::Debug for TokenSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenSet")
            .field("scope", &self.scope)
            .field("tokens", &"<redacted>")
            .finish()
    }
}

/// Parses a successful token response.
#[must_use]
pub fn parse_token_response(body: &str) -> Option<TokenSet> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    Some(TokenSet {
        access_token: s("access_token").filter(|t| !t.is_empty())?,
        refresh_token: s("refresh_token").filter(|t| !t.is_empty()),
        expires_in: v
            .get("expires_in")
            .and_then(serde_json::Value::as_i64)
            .filter(|n| *n > 0)?,
        scope: s("scope").unwrap_or_default(),
    })
}

/// What went wrong talking to the provider (REQ-CONN-003).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// Token expired or revoked: the owner must authorize again.
    ReauthRequired,
    /// The owner revoked access at the provider.
    Revoked,
    /// The API is not enabled for the project (owner prerequisite).
    ApiDisabled,
    /// Rate limited; try later.
    Quota {
        /// Milliseconds to wait, when the provider said.
        retry_after_ms: Option<u64>,
    },
    /// Provider or network unavailable.
    Unavailable,
    /// Anything else.
    Other,
}

/// Classifies a provider response. Nothing here ever returns success.
#[must_use]
pub fn classify_failure(status: u16, body: &str, retry_after_ms: Option<u64>) -> Failure {
    let lower = body.to_ascii_lowercase();
    match status {
        429 => Failure::Quota { retry_after_ms },
        400 if lower.contains("invalid_grant") => {
            if lower.contains("revoked") {
                Failure::Revoked
            } else {
                Failure::ReauthRequired
            }
        }
        401 => Failure::ReauthRequired,
        403 if lower.contains("accessnotconfigured")
            || lower.contains("service_disabled")
            || lower.contains("has not been used") =>
        {
            Failure::ApiDisabled
        }
        403 if lower.contains("ratelimitexceeded")
            || lower.contains("quotaexceeded")
            || lower.contains("userratelimit") =>
        {
            Failure::Quota { retry_after_ms }
        }
        500..=599 | 0 => Failure::Unavailable,
        _ => Failure::Other,
    }
}

// ---------------------------------------------------------------- lifecycle

/// Connector lifecycle (REQ-INTG-005).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnState {
    /// No client configuration yet.
    Unconfigured,
    /// Waiting for the owner in the browser.
    Authorizing,
    /// Authorized and healthy.
    Connected,
    /// Authorized but currently failing (quota, outage, API disabled).
    Degraded,
    /// The grant is no longer valid; the owner must sign in again.
    ReauthRequired,
    /// The owner disconnected.
    Disconnected,
    /// The provider says access was revoked.
    Revoked,
}

impl ConnState {
    /// Stable name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unconfigured => "UNCONFIGURED",
            Self::Authorizing => "AUTHORIZING",
            Self::Connected => "CONNECTED",
            Self::Degraded => "DEGRADED",
            Self::ReauthRequired => "REAUTH_REQUIRED",
            Self::Disconnected => "DISCONNECTED",
            Self::Revoked => "REVOKED",
        }
    }

    /// Parses a stable name.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        [
            Self::Unconfigured,
            Self::Authorizing,
            Self::Connected,
            Self::Degraded,
            Self::ReauthRequired,
            Self::Disconnected,
            Self::Revoked,
        ]
        .into_iter()
        .find(|x| x.as_str() == s)
    }

    /// Whether tools of this connector may be dispatched.
    #[must_use]
    pub const fn dispatchable(self) -> bool {
        matches!(self, Self::Connected)
    }
}

/// Events that move a connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A client configuration was imported.
    ClientImported,
    /// The owner started authorization.
    BeginAuth,
    /// Tokens were obtained.
    AuthSucceeded,
    /// Consent denied, expired or cancelled.
    AuthAbandoned,
    /// A provider failure.
    Failed(Failure),
    /// A later call succeeded.
    Recovered,
    /// The owner disconnected.
    OwnerDisconnect,
}

/// Next state, or `None` when the event is not allowed from `from`.
#[must_use]
pub fn next(from: ConnState, e: Event) -> Option<ConnState> {
    use ConnState::{
        Authorizing, Connected, Degraded, Disconnected, ReauthRequired, Revoked, Unconfigured,
    };
    Some(match (from, e) {
        (_, Event::ClientImported)
            if matches!(from, Unconfigured | Disconnected | Revoked | ReauthRequired) =>
        {
            Disconnected
        }
        (Disconnected | ReauthRequired | Revoked | Connected | Degraded, Event::BeginAuth) => {
            Authorizing
        }
        (Authorizing, Event::BeginAuth) => Authorizing,
        (Authorizing, Event::AuthSucceeded) => Connected,
        (Authorizing, Event::AuthAbandoned) => Disconnected,
        (Connected | Degraded, Event::Failed(f)) => match f {
            Failure::ReauthRequired => ReauthRequired,
            Failure::Revoked => Revoked,
            Failure::ApiDisabled
            | Failure::Quota { .. }
            | Failure::Unavailable
            | Failure::Other => Degraded,
        },
        (Degraded, Event::Recovered) => Connected,
        (Unconfigured, Event::OwnerDisconnect) => return None,
        (_, Event::OwnerDisconnect) => Disconnected,
        _ => return None,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const CLIENT: &str = r#"{"installed":{"client_id":"123-abc.apps.googleusercontent.com","project_id":"p","auth_uri":"https://accounts.google.com/o/oauth2/auth","token_uri":"https://oauth2.googleapis.com/token","client_secret":"TEST-SECRET-VALUE","redirect_uris":["http://localhost"]}}"#;

    #[test]
    fn a_valid_desktop_client_is_accepted_and_never_printed() {
        let c = parse_desktop_client(CLIENT).unwrap();
        assert_eq!(c.client_id, "123-abc.apps.googleusercontent.com");
        assert!(!format!("{c:?}").contains("TEST-SECRET-VALUE"));
    }

    #[test]
    fn malformed_web_service_account_and_injected_hosts_are_refused() {
        assert_eq!(
            parse_desktop_client("not json"),
            Err(ImportError::Malformed)
        );
        assert_eq!(parse_desktop_client("[]"), Err(ImportError::Malformed));
        assert_eq!(
            parse_desktop_client(&CLIENT.replace("installed", "web")),
            Err(ImportError::WebClient)
        );
        assert_eq!(
            parse_desktop_client(
                r#"{"type":"service_account","private_key":"x","client_email":"a@b"}"#
            ),
            Err(ImportError::ServiceAccount)
        );
        assert_eq!(
            parse_desktop_client(&CLIENT.replace("oauth2.googleapis.com", "evil.example")),
            Err(ImportError::HostInjection)
        );
        assert_eq!(
            parse_desktop_client(
                &CLIENT.replace("accounts.google.com", "accounts.google.com.evil.test")
            ),
            Err(ImportError::HostInjection)
        );
        assert_eq!(
            parse_desktop_client(&CLIENT.replace("http://localhost", "https://evil.example/cb")),
            Err(ImportError::BadRedirect)
        );
        assert_eq!(
            parse_desktop_client(&CLIENT.replace("123-abc.apps.googleusercontent.com", "123")),
            Err(ImportError::BadField)
        );
        assert_eq!(
            parse_desktop_client(&CLIENT.replace("TEST-SECRET-VALUE", "")),
            Err(ImportError::BadField)
        );
        assert_eq!(
            parse_desktop_client(&"x".repeat(9000)),
            Err(ImportError::TooLarge)
        );
        assert_eq!(
            parse_desktop_client(
                &CLIENT
                    .replace("}}", r#","extra":1}}"#)
                    .replace("{\"installed\"", "{\"other\":1,\"installed\"")
            ),
            Err(ImportError::Malformed)
        );
    }

    #[test]
    fn pkce_follows_rfc7636() {
        // RFC 7636 appendix B vector: verifier -> challenge.
        let v = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            b64url(&Sha256::digest(v.as_bytes())),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let p = Pkce::from_random(&[7; 32]);
        assert_eq!(p.verifier.len(), 43);
        assert_eq!(p.challenge.len(), 43);
        assert!(!format!("{p:?}").contains(&p.verifier));
        assert_eq!(b64url(b"\xff\xfe"), "__4");
    }

    #[test]
    fn authorization_url_carries_pkce_state_and_a_loopback_redirect() {
        let c = parse_desktop_client(CLIENT).unwrap();
        let u = authorization_url(
            &c,
            &[
                "openid".into(),
                "https://www.googleapis.com/auth/gmail.readonly".into(),
            ],
            "st",
            "ch",
            "http://127.0.0.1:5555/cb",
        );
        assert!(u.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        for p in [
            "code_challenge=ch",
            "code_challenge_method=S256",
            "state=st",
            "redirect_uri=http%3A%2F%2F127.0.0.1%3A5555%2Fcb",
            "response_type=code",
            "scope=openid%20https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fgmail.readonly",
        ] {
            assert!(u.contains(p), "{p} in {u}");
        }
        assert!(
            !u.contains("TEST-SECRET"),
            "the secret never goes in the browser URL"
        );
    }

    #[test]
    fn callbacks_reject_mismatch_replay_expiry_and_denial() {
        let mut p = Pendings::default();
        let pend = |s| Pending {
            verifier: "v".into(),
            redirect_uri: "http://127.0.0.1:1/cb".into(),
            scopes: vec!["openid".into()],
            started: s,
        };
        p.start("good".into(), pend(1000), 1000);
        assert_eq!(
            parse_callback("code=abc&state=good"),
            Callback::Code {
                code: "abc".into(),
                state: "good".into()
            }
        );
        assert_eq!(
            p.complete(&parse_callback("code=abc&state=forged"), 1001)
                .unwrap_err(),
            CallbackError::StateMismatch
        );
        let (got, code) = p
            .complete(&parse_callback("code=abc&state=good"), 1001)
            .unwrap();
        assert_eq!((got.verifier.as_str(), code.as_str()), ("v", "abc"));
        assert_eq!(
            p.complete(&parse_callback("code=abc&state=good"), 1002)
                .unwrap_err(),
            CallbackError::Replay
        );
        p.start("old".into(), pend(1000), 1000);
        assert_eq!(
            p.complete(&parse_callback("code=c&state=old"), 1000 + 301)
                .unwrap_err(),
            CallbackError::Expired
        );
        p.start("deny".into(), pend(2000), 2000);
        assert_eq!(
            parse_callback("error=access_denied&state=deny"),
            Callback::Denied {
                state: Some("deny".into())
            }
        );
        assert_eq!(
            p.complete(&parse_callback("error=access_denied&state=deny"), 2001)
                .unwrap_err(),
            CallbackError::Denied
        );
        assert_eq!(
            p.complete(&parse_callback("code=c&state=deny"), 2002)
                .unwrap_err(),
            CallbackError::StateMismatch,
            "a denied authorization cannot be completed later"
        );
        assert_eq!(parse_callback("foo=bar"), Callback::Invalid);
        assert_eq!(parse_callback("code=&state="), Callback::Invalid);
    }

    #[test]
    fn partial_grants_expose_only_verified_operations() {
        let req: Vec<String> = GOOGLE.scopes.iter().map(|s| (*s).to_owned()).collect();
        // Gmail read granted, Calendar write denied.
        let r = reconcile(
            &GOOGLE,
            &req,
            "openid https://www.googleapis.com/auth/gmail.readonly https://www.googleapis.com/auth/drive",
        );
        assert!(r.partial);
        assert_eq!(r.unexpected, ["https://www.googleapis.com/auth/drive"]);
        assert!(r.missing.iter().any(|m| m.ends_with("calendar.events")));
        assert_eq!(GOOGLE.available(&r.granted), ["gmail.messages.list"]);
        assert!(
            GOOGLE
                .check_call(
                    "gmail.messages.list",
                    "gmail.googleapis.com",
                    "/gmail/v1/users/me/messages?x=1",
                    &r.granted
                )
                .is_ok()
        );
        assert_eq!(
            GOOGLE
                .check_call(
                    "calendar.events.insert",
                    "www.googleapis.com",
                    "/calendar/v3/calendars/primary/events",
                    &r.granted
                )
                .unwrap_err(),
            Blocked::ScopeNotGranted
        );
        // Reconnect with changed scopes: the available set changes.
        let r2 = reconcile(&GOOGLE, &req, &GOOGLE.scopes.join(" "));
        assert!(!r2.partial && GOOGLE.available(&r2.granted).len() == 6);
    }

    #[test]
    fn unknown_endpoints_operations_and_traversal_are_blocked() {
        let all: Vec<String> = GOOGLE.scopes.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(
            GOOGLE
                .check_call("gmail.messages.delete", "gmail.googleapis.com", "/x", &all)
                .unwrap_err(),
            Blocked::UnknownOperation
        );
        assert_eq!(
            GOOGLE
                .check_call(
                    "gmail.messages.list",
                    "evil.example",
                    "/gmail/v1/users/me/messages",
                    &all
                )
                .unwrap_err(),
            Blocked::UnknownEndpoint
        );
        assert_eq!(
            GOOGLE
                .check_call(
                    "gmail.messages.list",
                    "gmail.googleapis.com",
                    "/gmail/v1/users/me/settings",
                    &all
                )
                .unwrap_err(),
            Blocked::UnknownEndpoint
        );
        assert_eq!(
            GOOGLE
                .check_call(
                    "gmail.messages.list",
                    "gmail.googleapis.com",
                    "/gmail/v1/users/me/messages/../../x",
                    &all
                )
                .unwrap_err(),
            Blocked::UnknownEndpoint
        );
    }

    #[test]
    fn provider_failures_are_classified_never_turned_into_success() {
        assert_eq!(
            classify_failure(
                400,
                r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#,
                None
            ),
            Failure::Revoked
        );
        assert_eq!(
            classify_failure(400, r#"{"error":"invalid_grant"}"#, None),
            Failure::ReauthRequired
        );
        assert_eq!(classify_failure(401, "", None), Failure::ReauthRequired);
        assert_eq!(
            classify_failure(
                403,
                r#"{"error":{"errors":[{"reason":"accessNotConfigured"}]}}"#,
                None
            ),
            Failure::ApiDisabled
        );
        assert_eq!(
            classify_failure(429, "", Some(5000)),
            Failure::Quota {
                retry_after_ms: Some(5000)
            }
        );
        assert_eq!(classify_failure(503, "", None), Failure::Unavailable);
        assert_eq!(classify_failure(0, "", None), Failure::Unavailable);
        assert_eq!(classify_failure(418, "", None), Failure::Other);
        assert!(
            parse_token_response(
                r#"{"access_token":"a","expires_in":3599,"scope":"openid","refresh_token":"r"}"#
            )
            .is_some()
        );
        assert!(parse_token_response(r#"{"error":"invalid_grant"}"#).is_none());
        assert!(parse_token_response(r#"{"access_token":"a","expires_in":0}"#).is_none());
        let t = parse_token_response(
            r#"{"access_token":"SECRET-A","refresh_token":"SECRET-R","expires_in":10}"#,
        )
        .unwrap();
        assert!(!format!("{t:?}").contains("SECRET"));
    }

    #[test]
    fn connector_content_is_sensitive_and_a_canary_never_leaves_toward_an_internal_destination() {
        use crate::DataClass;
        use crate::egress::{ConnectorPolicy, DenyReason, Verdict, decide};
        let nim_like = ConnectorPolicy {
            enabled: true,
            max_class: DataClass::Internal,
            purposes: vec!["inference".into()],
        };
        for o in GOOGLE.operations {
            let class = DataClass::parse(o.data_class).unwrap();
            assert_eq!(
                class,
                DataClass::Sensitive,
                "{} returns mail or calendar content",
                o.name
            );
            assert_eq!(
                decide(
                    true,
                    Some(&nim_like),
                    Some(class),
                    "inference",
                    "CANARY-mail-body-7731"
                ),
                Verdict::Deny(DenyReason::ClassNotAllowed)
            );
        }
        // Unclassified connector content is refused too: the label is mandatory.
        assert_eq!(
            decide(true, Some(&nim_like), None, "inference", "CANARY"),
            Verdict::Deny(DenyReason::Unclassified)
        );
    }

    #[test]
    fn lifecycle_moves_only_along_allowed_edges() {
        use ConnState::*;
        assert_eq!(
            next(Unconfigured, Event::ClientImported),
            Some(Disconnected)
        );
        assert_eq!(next(Disconnected, Event::BeginAuth), Some(Authorizing));
        assert_eq!(next(Authorizing, Event::AuthSucceeded), Some(Connected));
        assert_eq!(next(Authorizing, Event::AuthAbandoned), Some(Disconnected));
        assert_eq!(
            next(
                Connected,
                Event::Failed(Failure::Quota {
                    retry_after_ms: None
                })
            ),
            Some(Degraded)
        );
        assert_eq!(next(Degraded, Event::Recovered), Some(Connected));
        assert_eq!(
            next(Connected, Event::Failed(Failure::ReauthRequired)),
            Some(ReauthRequired)
        );
        assert_eq!(
            next(Connected, Event::Failed(Failure::Revoked)),
            Some(Revoked)
        );
        assert_eq!(next(ReauthRequired, Event::BeginAuth), Some(Authorizing));
        assert_eq!(next(Connected, Event::OwnerDisconnect), Some(Disconnected));
        assert_eq!(
            next(Unconfigured, Event::BeginAuth),
            None,
            "no client, no authorization"
        );
        assert_eq!(next(Unconfigured, Event::AuthSucceeded), None);
        assert_eq!(next(Disconnected, Event::Recovered), None);
        assert_eq!(next(Authorizing, Event::Failed(Failure::Unavailable)), None);
        assert!(
            Connected.dispatchable()
                && !Degraded.dispatchable()
                && !ReauthRequired.dispatchable()
                && !Revoked.dispatchable()
        );
        for s in [
            Unconfigured,
            Authorizing,
            Connected,
            Degraded,
            ReauthRequired,
            Disconnected,
            Revoked,
        ] {
            assert_eq!(ConnState::parse(s.as_str()), Some(s));
        }
    }
}
