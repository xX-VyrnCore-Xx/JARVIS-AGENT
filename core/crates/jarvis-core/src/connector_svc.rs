//! `ConnectorService`: Google OAuth lifecycle (REQ-GOOG-101..104, REQ-INTG-001, REQ-INTG-002,
//! REQ-INTG-005, REQ-CONN-003).
//!
//! The owner imports a Desktop client file, the Core builds the PKCE authorization URL for the system
//! browser and listens on a loopback port for the single redirect. Tokens are sealed in the store and
//! never leave it; every provider failure moves the connector to an explicit state and tools are
//! offered only while it is CONNECTED and only for scopes actually granted.

use std::sync::Arc;
use std::time::Duration;

use jarvis_contracts::v1::{
    BeginAuthRequest, BeginAuthResponse, CheckCallRequest, CheckCallResponse, ConnectorStatus,
    ConnectorStatusRequest, ConnectorStatusResponse, DisconnectRequest, ImportClientRequest,
    ReadItem, ReadRequest, ReadResponse, RefreshRequest,
    connector_service_server::ConnectorService,
};
use jarvis_domain::oauth::{
    self, CallbackError, ConnState, Event, Failure, GOOGLE, Pending, TokenSet,
};
use jarvis_store::AccountRow;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tonic::{Request, Response, Status};
use tracing::{error, warn};

use crate::Daemon;
use crate::http::{Endpoint, get_text, post_form, post_json_text, request_with};
use crate::service::Svc;

const PROVIDER: &str = "google";

fn provider(p: &str) -> Result<(), Status> {
    if p == PROVIDER {
        Ok(())
    } else {
        Err(Status::invalid_argument("unknown provider"))
    }
}

fn unavailable(e: &impl std::fmt::Debug) -> Status {
    error!(error = ?e, "connector store failure");
    Status::unavailable("connector store unavailable")
}

fn random<const N: usize>() -> Result<[u8; N], Status> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|_| Status::internal("no randomness available"))?;
    Ok(b)
}

fn status_of(a: Option<&AccountRow>) -> ConnectorStatus {
    let Some(a) = a else {
        return ConnectorStatus {
            provider: PROVIDER.into(),
            state: ConnState::Unconfigured.as_str().into(),
            ..Default::default()
        };
    };
    let granted: Vec<String> = a
        .granted_scopes
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let missing: Vec<String> = a
        .requested_scopes
        .split_whitespace()
        .filter(|r| !granted.iter().any(|g| g == r))
        .map(str::to_owned)
        .collect();
    let available = if a.state.dispatchable() {
        GOOGLE
            .available(&granted)
            .into_iter()
            .map(str::to_owned)
            .collect()
    } else {
        Vec::new()
    };
    ConnectorStatus {
        provider: a.provider.clone(),
        state: a.state.as_str().into(),
        granted_scopes: granted,
        missing_scopes: missing,
        available_operations: available,
        scope_revision: a.scope_revision,
        detail: a.detail.clone(),
        has_client: a.has_client,
        access_expires_at: a.access_expires_at.unwrap_or(0),
    }
}

fn describe(f: Failure) -> &'static str {
    match f {
        Failure::ReauthRequired => "sign-in expired: authorize again",
        Failure::Revoked => "access was revoked at the provider",
        Failure::ApiDisabled => "the API is not enabled for the Google Cloud project",
        Failure::Quota { .. } => "rate limited by the provider",
        Failure::Unavailable => "the provider could not be reached",
        Failure::Other => "the provider answered unexpectedly",
    }
}

impl Daemon {
    /// Test seam: replaces Google's token endpoint with a loopback `http://127.0.0.1:port/path`.
    /// Anything else is refused, so a production Core can only ever talk to Google.
    pub fn set_oauth_test_endpoint(&self, url: &str) -> Result<(), String> {
        let rest = url
            .strip_prefix("http://127.0.0.1:")
            .ok_or("only http://127.0.0.1:PORT/PATH is accepted")?;
        let (port, path) = rest.split_once('/').ok_or("missing path")?;
        let port: u16 = port.parse().map_err(|_| "bad port")?;
        self.oauth_token
            .set(Endpoint {
                host: "127.0.0.1".into(),
                port,
                path: format!("/{path}"),
                tls: false,
                api_key: None,
            })
            .map_err(|_| "already set".to_owned())
    }

    /// Test seam: sends Google API reads to `127.0.0.1:port` over plain HTTP (loopback only).
    pub fn set_google_api_test_port(&self, port: u16) {
        let _ = self.google_api_port.set(port);
    }

    fn token_endpoint(&self, path: Option<&str>) -> Endpoint {
        let mut ep = self.oauth_token.get().cloned().unwrap_or(Endpoint {
            host: "oauth2.googleapis.com".into(),
            port: 443,
            path: "/token".into(),
            tls: true,
            api_key: None,
        });
        if let Some(p) = path {
            ep.path = p.to_owned();
        }
        ep
    }

    async fn token_call(&self, form: &str) -> Result<TokenSet, Failure> {
        match post_form(&self.token_endpoint(None), form, 64 * 1024).await {
            Err(_) => Err(Failure::Unavailable),
            Ok((200, body, _)) => oauth::parse_token_response(&body).ok_or(Failure::Other),
            Ok((status, body, retry)) => Err(oauth::classify_failure(status, &body, retry)),
        }
    }

    async fn client_of(&self, principal: &str) -> Result<oauth::DesktopClient, Status> {
        let json = self
            .store
            .connector_client(PROVIDER, principal)
            .await
            .map_err(|e| unavailable(&e))?
            .ok_or_else(|| Status::failed_precondition("no client configuration imported"))?;
        oauth::parse_desktop_client(&json).map_err(|_| {
            Status::failed_precondition("stored client configuration is invalid; import it again")
        })
    }

    async fn apply(&self, principal: &str, ev: Event, detail: &str) -> Result<AccountRow, Status> {
        self.store
            .connector_apply(PROVIDER, principal, ev, detail, self.clock.now())
            .await
            .map_err(|e| match e {
                jarvis_store::StoreError::Corrupt("transition not allowed") => {
                    Status::failed_precondition("not allowed in the connector's current state")
                }
                jarvis_store::StoreError::Corrupt("connector is not configured") => {
                    Status::failed_precondition("connector is not configured")
                }
                other => unavailable(&other),
            })
    }

    /// Finishes an authorization: exchange the code (PKCE verifier + loopback redirect), reconcile
    /// the granted scopes, seal the tokens and move the connector to CONNECTED.
    async fn finish_auth(self: &Arc<Self>, principal: &str, p: &Pending, code: &str) {
        let client = match self.client_of(principal).await {
            Ok(c) => c,
            Err(_) => {
                let _ = self
                    .apply(
                        principal,
                        Event::AuthAbandoned,
                        "client configuration missing",
                    )
                    .await;
                return;
            }
        };
        let form = oauth::form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", &client.client_id),
            ("client_secret", &client.client_secret),
            ("redirect_uri", &p.redirect_uri),
            ("code_verifier", &p.verifier),
        ]);
        match self.token_call(&form).await {
            Ok(t) => {
                let r = oauth::reconcile(&GOOGLE, &p.scopes, &t.scope);
                let Some(refresh) = t.refresh_token.clone() else {
                    let _ = self
                        .apply(
                            principal,
                            Event::AuthAbandoned,
                            "the provider returned no refresh token",
                        )
                        .await;
                    return;
                };
                let expires = self.clock.now() + time::Duration::seconds(t.expires_in);
                let sealed = serde_json::json!({"access_token": t.access_token, "refresh_token": refresh, "expires_at": expires.unix_timestamp()}).to_string();
                let saved = self
                    .store
                    .connector_save_tokens(
                        PROVIDER,
                        principal,
                        &sealed,
                        &r.granted.join(" "),
                        expires,
                        self.clock.now(),
                    )
                    .await;
                if saved.is_err() {
                    let _ = self
                        .apply(
                            principal,
                            Event::AuthAbandoned,
                            "tokens could not be stored",
                        )
                        .await;
                    return;
                }
                let detail = if r.partial {
                    format!("partial grant, missing {} scope(s)", r.missing.len())
                } else {
                    String::new()
                };
                let _ = self.apply(principal, Event::AuthSucceeded, &detail).await;
                self.inc("connectors.authorized");
            }
            Err(f) => {
                let _ = self
                    .apply(principal, Event::AuthAbandoned, describe(f))
                    .await;
            }
        }
    }

    /// Serves the loopback redirect: forged or stray requests are answered and ignored, a denial or an
    /// expiry ends the attempt, a valid callback completes it. Gives up after five minutes.
    async fn serve_redirect(self: Arc<Self>, principal: String, listener: tokio::net::TcpListener) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(300);
        loop {
            let Ok(Ok((mut sock, _))) = tokio::time::timeout_at(deadline, listener.accept()).await
            else {
                let _ = self
                    .apply(&principal, Event::AuthAbandoned, "authorization timed out")
                    .await;
                return;
            };
            let mut buf = vec![0u8; 8192];
            let n = match tokio::time::timeout(Duration::from_secs(5), sock.read(&mut buf)).await {
                Ok(Ok(n)) => n,
                _ => continue,
            };
            let head = String::from_utf8_lossy(&buf[..n]).into_owned();
            let target = head
                .lines()
                .next()
                .and_then(|l| l.strip_prefix("GET "))
                .and_then(|l| l.split(' ').next())
                .unwrap_or("");
            let Some(query) = target.strip_prefix("/cb?") else {
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                    )
                    .await;
                continue;
            };
            let cb = oauth::parse_callback(query);
            let now = self.clock.now().unix_timestamp();
            let outcome = self
                .oauth_pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .complete(&cb, now);
            let (msg, done) = match &outcome {
                Ok(_) => (
                    "JARVIS: autorizzazione ricevuta. Puoi chiudere questa scheda.",
                    true,
                ),
                Err(CallbackError::Denied) => (
                    "JARVIS: consenso negato. Puoi chiudere questa scheda.",
                    true,
                ),
                Err(CallbackError::Expired) => {
                    ("JARVIS: autorizzazione scaduta. Riprova dall'app.", true)
                }
                Err(_) => ("JARVIS: richiesta non valida.", false),
            };
            let body =
                format!("<!doctype html><meta charset=utf-8><title>JARVIS</title><p>{msg}</p>");
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            match outcome {
                Ok((p, code)) => {
                    self.finish_auth(&principal, &p, &code).await;
                    return;
                }
                Err(CallbackError::Denied) => {
                    let _ = self
                        .apply(&principal, Event::AuthAbandoned, "consent denied")
                        .await;
                    return;
                }
                Err(CallbackError::Expired) => {
                    let _ = self
                        .apply(&principal, Event::AuthAbandoned, "authorization expired")
                        .await;
                    return;
                }
                Err(e) => {
                    warn!(reason = %e, "ignored an invalid OAuth callback");
                    if !done {
                        continue;
                    }
                }
            }
        }
    }

    /// Refreshes the access token. Success keeps or restores CONNECTED; each failure moves the
    /// connector to the state it deserves and no tool is offered afterwards.
    async fn refresh(&self, principal: &str) -> Result<AccountRow, Status> {
        let acct = self
            .store
            .connector_account(PROVIDER, principal)
            .await
            .map_err(|e| unavailable(&e))?;
        let acct = acct
            .filter(|a| matches!(a.state, ConnState::Connected | ConnState::Degraded))
            .ok_or_else(|| Status::failed_precondition("the connector is not connected"))?;
        let client = self.client_of(principal).await?;
        let tokens = self
            .store
            .connector_tokens(PROVIDER, principal)
            .await
            .map_err(|e| unavailable(&e))?
            .ok_or_else(|| Status::failed_precondition("no tokens stored"))?;
        let v: serde_json::Value = serde_json::from_str(&tokens)
            .map_err(|_| Status::data_loss("stored tokens are unreadable"))?;
        let refresh = v
            .get("refresh_token")
            .and_then(|t| t.as_str())
            .ok_or_else(|| Status::data_loss("stored tokens are unreadable"))?
            .to_owned();
        let form = oauth::form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh),
            ("client_id", &client.client_id),
            ("client_secret", &client.client_secret),
        ]);
        match self.token_call(&form).await {
            Ok(t) => {
                let expires = self.clock.now() + time::Duration::seconds(t.expires_in);
                let granted = if t.scope.is_empty() {
                    acct.granted_scopes.clone()
                } else {
                    oauth::reconcile(&GOOGLE, &[], &t.scope).granted.join(" ")
                };
                let sealed = serde_json::json!({"access_token": t.access_token, "refresh_token": t.refresh_token.unwrap_or(refresh), "expires_at": expires.unix_timestamp()}).to_string();
                self.store
                    .connector_save_tokens(
                        PROVIDER,
                        principal,
                        &sealed,
                        &granted,
                        expires,
                        self.clock.now(),
                    )
                    .await
                    .map_err(|e| unavailable(&e))?;
                if acct.state == ConnState::Degraded {
                    return self.apply(principal, Event::Recovered, "").await;
                }
                Ok(self
                    .store
                    .connector_account(PROVIDER, principal)
                    .await
                    .map_err(|e| unavailable(&e))?
                    .unwrap_or(acct))
            }
            Err(f) => {
                self.inc("connectors.failures");
                self.apply(principal, Event::Failed(f), describe(f)).await
            }
        }
    }
}

/// Percent-encodes everything but unreserved characters (query values).
fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

impl Daemon {
    /// A valid access token for the owner, refreshing it first when it is about to expire.
    async fn access_token(&self, principal: &str) -> Result<String, Status> {
        for attempt in 0..2 {
            let tokens = self
                .store
                .connector_tokens(PROVIDER, principal)
                .await
                .map_err(|e| unavailable(&e))?
                .ok_or_else(|| Status::failed_precondition("no tokens stored"))?;
            let v: serde_json::Value = serde_json::from_str(&tokens)
                .map_err(|_| Status::data_loss("stored tokens are unreadable"))?;
            let fresh =
                v["expires_at"].as_i64().unwrap_or(0) > self.clock.now().unix_timestamp() + 60;
            match (fresh, v["access_token"].as_str()) {
                (true, Some(t)) => return Ok(t.to_owned()),
                _ if attempt == 0 => {
                    self.refresh(principal).await?;
                }
                _ => {}
            }
        }
        Err(Status::failed_precondition(
            "the access token could not be renewed",
        ))
    }

    fn api(&self, host: &str, path: String, token: &str) -> Endpoint {
        match self.google_api_port.get() {
            Some(port) => Endpoint {
                host: "127.0.0.1".into(),
                port: *port,
                path,
                tls: false,
                api_key: Some(token.to_owned()),
            },
            None => Endpoint {
                host: host.to_owned(),
                port: 443,
                path,
                tls: true,
                api_key: Some(token.to_owned()),
            },
        }
    }

    /// One GET against a declared operation; a 401 sends the connector to the state Google's answer implies.
    async fn api_get(
        &self,
        principal: &str,
        op: &str,
        host: &str,
        path: String,
        token: &str,
    ) -> Result<serde_json::Value, Status> {
        let granted: Vec<String> = self
            .store
            .connector_account(PROVIDER, principal)
            .await
            .map_err(|e| unavailable(&e))?
            .map(|a| {
                a.granted_scopes
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        GOOGLE
            .check_call(op, host, path.split('?').next().unwrap_or(&path), &granted)
            .map_err(|b| Status::permission_denied(b.to_string()))?;
        self.inc("connectors.reads");
        let (status, body) = get_text(&self.api(host, path, token), 512 * 1024)
            .await
            .map_err(|_| Status::unavailable("Google non è raggiungibile"))?;
        match status {
            200 => serde_json::from_str(&body)
                .map_err(|_| Status::unavailable("risposta di Google non valida")),
            401 => {
                let f = oauth::classify_failure(401, &body, None);
                self.apply(principal, Event::Failed(f), describe(f)).await?;
                Err(Status::failed_precondition(
                    "Google ha rifiutato l'accesso: serve un nuovo accesso",
                ))
            }
            403 => Err(Status::permission_denied(
                "Google ha negato la richiesta (API non abilitata nel progetto o permesso mancante)",
            )),
            _ => Err(Status::unavailable(format!("Google ha risposto {status}"))),
        }
    }

    /// Creates one event in the owner's primary calendar (ADR-040). The caller has already obtained the owner's approval
    /// for exactly these fields. The event id is derived from the run, so repeating the call after an unconfirmed
    /// answer cannot create a second event: Google answers 409 and that is success. `Err((unknown, why))` says whether
    /// the effect may nevertheless have happened.
    pub(crate) async fn create_calendar_event(
        &self,
        principal: &str,
        run: uuid::Uuid,
        fields: &[(String, String)],
    ) -> Result<String, (bool, &'static str)> {
        let get = |n: &str| {
            fields
                .iter()
                .find(|(k, _)| k == n)
                .map_or("", |(_, v)| v.as_str())
        };
        let granted: Vec<String> = match self.store.connector_account(PROVIDER, principal).await {
            Ok(Some(a)) if a.state.dispatchable() => a
                .granted_scopes
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
            Ok(_) => return Err((false, "connector_not_connected")),
            Err(_) => return Err((false, "store_unavailable")),
        };
        const PATH: &str = "/calendar/v3/calendars/primary/events";
        GOOGLE
            .check_call(
                "calendar.events.insert",
                "www.googleapis.com",
                PATH,
                &granted,
            )
            .map_err(|_| (false, "calendar_write_not_granted"))?;
        let token = self
            .access_token(principal)
            .await
            .map_err(|_| (false, "no_access_token"))?;
        // Calendar event ids: 5-1024 characters of a-v and 0-9; lower-case hex of the run id qualifies.
        let id = run.simple().to_string();
        let mut body = serde_json::json!({
            "id": id,
            "summary": get("summary"),
            "start": {"dateTime": get("start")},
            "end": {"dateTime": get("end")},
        });
        if !get("description").is_empty() {
            body["description"] = serde_json::Value::String(get("description").to_owned());
        }
        self.inc("connectors.writes");
        let ep = self.api("www.googleapis.com", PATH.to_owned(), &token);
        let (status, text) = post_json_text(&ep, &body.to_string(), 64 * 1024)
            .await
            .map_err(|_| (true, "not_confirmed"))?;
        match status {
            200 | 201 => Ok(format!(
                "Evento creato: {} ({id})",
                clip(get("summary"), 120)
            )),
            409 => Ok(format!(
                "Evento già creato da questa approvazione: {} ({id})",
                clip(get("summary"), 120)
            )),
            401 => {
                let f = oauth::classify_failure(401, &text, None);
                let _ = self.apply(principal, Event::Failed(f), describe(f)).await;
                Err((false, "reauthorization_needed"))
            }
            403 => Err((false, "google_denied")),
            400 => Err((false, "google_rejected_the_fields")),
            s if s >= 500 => Err((true, "google_error_not_confirmed")),
            _ => Err((false, "google_refused")),
        }
    }

    /// Changes or deletes the one event of the owner's primary calendar that has exactly this title and start (ADR-040
    /// amended). The owner approved these exact fields. The event is looked up first and must be unique; nothing is
    /// touched otherwise. `Err((unknown, why))` says whether the effect may nevertheless have happened.
    pub(crate) async fn change_calendar_event(
        &self,
        principal: &str,
        tool: &str,
        fields: &[(String, String)],
    ) -> Result<String, (bool, &'static str)> {
        use time::OffsetDateTime;
        use time::format_description::well_known::Rfc3339;
        let get = |n: &str| {
            fields
                .iter()
                .find(|(k, _)| k == n)
                .map_or("", |(_, v)| v.as_str())
        };
        let granted: Vec<String> = match self.store.connector_account(PROVIDER, principal).await {
            Ok(Some(a)) if a.state.dispatchable() => a
                .granted_scopes
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
            Ok(_) => return Err((false, "connector_not_connected")),
            Err(_) => return Err((false, "store_unavailable")),
        };
        let op = if tool == "calendar.event.delete" {
            "calendar.events.delete"
        } else {
            "calendar.events.update"
        };
        const PATH: &str = "/calendar/v3/calendars/primary/events";
        GOOGLE
            .check_call(op, "www.googleapis.com", PATH, &granted)
            .map_err(|_| (false, "calendar_write_not_granted"))?;
        let start =
            OffsetDateTime::parse(get("start"), &Rfc3339).map_err(|_| (false, "invalid_start"))?;
        let utc = |t: OffsetDateTime| {
            let t = t.to_offset(time::UtcOffset::UTC);
            format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
                t.year(),
                u8::from(t.month()),
                t.day(),
                t.hour(),
                t.minute(),
                t.second()
            )
        };
        let token = self
            .access_token(principal)
            .await
            .map_err(|_| (false, "no_access_token"))?;
        let list = format!(
            "{PATH}?singleEvents=true&maxResults=10&timeMin={}&timeMax={}",
            enc(&utc(start - time::Duration::minutes(1))),
            enc(&utc(start + time::Duration::minutes(1)))
        );
        let (status, text) = get_text(&self.api("www.googleapis.com", list, &token), 256 * 1024)
            .await
            .map_err(|_| (false, "calendar_unreachable"))?;
        match status {
            200 => {}
            401 => {
                let f = oauth::classify_failure(401, &text, None);
                let _ = self.apply(principal, Event::Failed(f), describe(f)).await;
                return Err((false, "reauthorization_needed"));
            }
            403 => return Err((false, "google_denied")),
            _ => return Err((false, "calendar_unreachable")),
        }
        let v: serde_json::Value =
            serde_json::from_str(&text).map_err(|_| (false, "calendar_unreachable"))?;
        let hits: Vec<&serde_json::Value> = v["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| {
                e["summary"].as_str() == Some(get("summary"))
                    && e["start"]["dateTime"]
                        .as_str()
                        .and_then(|d| OffsetDateTime::parse(d, &Rfc3339).ok())
                        == Some(start)
            })
            .collect();
        let id = match hits.as_slice() {
            [one] => one["id"].as_str().unwrap_or_default().to_owned(),
            [] => return Err((false, "event_not_found")),
            _ => return Err((false, "event_ambiguous")),
        };
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err((false, "event_not_found"));
        }
        let path = format!("{PATH}/{id}");
        self.inc("connectors.writes");
        let ep = self.api("www.googleapis.com", path, &token);
        let (method, body) = if tool == "calendar.event.delete" {
            ("DELETE", None)
        } else {
            let mut b = serde_json::Map::new();
            if !get("new_summary").is_empty() {
                b.insert("summary".into(), get("new_summary").into());
            }
            if !get("new_start").is_empty() {
                b.insert(
                    "start".into(),
                    serde_json::json!({"dateTime": get("new_start")}),
                );
                b.insert(
                    "end".into(),
                    serde_json::json!({"dateTime": get("new_end")}),
                );
            }
            ("PATCH", Some(serde_json::Value::Object(b).to_string()))
        };
        let (status, text) =
            request_with(&ep, method, "application/json", body.as_deref(), 64 * 1024)
                .await
                .map_err(|_| (true, "not_confirmed"))?;
        match status {
            200 | 204 => Ok(if tool == "calendar.event.delete" {
                format!("Evento eliminato: {}", clip(get("summary"), 120))
            } else {
                format!("Evento modificato: {}", clip(get("summary"), 120))
            }),
            404 | 410 if tool == "calendar.event.delete" => Ok(format!(
                "Evento già eliminato: {}",
                clip(get("summary"), 120)
            )),
            401 => {
                let f = oauth::classify_failure(401, &text, None);
                let _ = self.apply(principal, Event::Failed(f), describe(f)).await;
                Err((false, "reauthorization_needed"))
            }
            403 => Err((false, "google_denied")),
            400 => Err((false, "google_rejected_the_fields")),
            s if s >= 500 => Err((true, "google_error_not_confirmed")),
            _ => Err((false, "google_refused")),
        }
    }

    /// Stores one draft in the owner's Gmail (ADR-040). Never sends. Gmail gives drafts no client-chosen id, so after an
    /// answer that did not arrive the effect is reported as unknown and nothing is repeated.
    pub(crate) async fn create_gmail_draft(
        &self,
        principal: &str,
        fields: &[(String, String)],
    ) -> Result<String, (bool, &'static str)> {
        let get = |n: &str| {
            fields
                .iter()
                .find(|(k, _)| k == n)
                .map_or("", |(_, v)| v.as_str())
        };
        let granted: Vec<String> = match self.store.connector_account(PROVIDER, principal).await {
            Ok(Some(a)) if a.state.dispatchable() => a
                .granted_scopes
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
            Ok(_) => return Err((false, "connector_not_connected")),
            Err(_) => return Err((false, "store_unavailable")),
        };
        const PATH: &str = "/gmail/v1/users/me/drafts";
        GOOGLE
            .check_call(
                "gmail.drafts.create",
                "gmail.googleapis.com",
                PATH,
                &granted,
            )
            .map_err(|_| (false, "mail_draft_not_granted"))?;
        let raw = jarvis_domain::mail::draft_raw(get("to"), get("subject"), get("body"))
            .ok_or((false, "invalid_draft"))?;
        let token = self
            .access_token(principal)
            .await
            .map_err(|_| (false, "no_access_token"))?;
        let body = serde_json::json!({"message": {"raw": raw}});
        self.inc("connectors.writes");
        let ep = self.api("gmail.googleapis.com", PATH.to_owned(), &token);
        let (status, text) = post_json_text(&ep, &body.to_string(), 64 * 1024)
            .await
            .map_err(|_| (true, "not_confirmed"))?;
        match status {
            200 | 201 => {
                let id = serde_json::from_str::<serde_json::Value>(&text)
                    .ok()
                    .and_then(|v| v["id"].as_str().map(str::to_owned))
                    .unwrap_or_default();
                Ok(format!(
                    "Bozza salvata in Gmail per {} (id {}). Non è stata inviata.",
                    clip(get("to"), 120),
                    clip(&id, 40)
                ))
            }
            401 => {
                let f = oauth::classify_failure(401, &text, None);
                let _ = self.apply(principal, Event::Failed(f), describe(f)).await;
                Err((false, "reauthorization_needed"))
            }
            403 => Err((false, "google_denied")),
            400 => Err((false, "google_rejected_the_fields")),
            s if s >= 500 => Err((true, "google_error_not_confirmed")),
            _ => Err((false, "google_refused")),
        }
    }

    /// Stores a reply draft in the thread of the latest message whose subject is exactly the one the owner named (ADR-040
    /// amended). Reads that one thread's headers, writes one draft, sends nothing. Needs both the read and the compose
    /// permission. After an answer that did not arrive the effect is unknown and nothing is repeated.
    pub(crate) async fn create_gmail_reply(
        &self,
        principal: &str,
        fields: &[(String, String)],
    ) -> Result<String, (bool, &'static str)> {
        let get = |n: &str| {
            fields
                .iter()
                .find(|(k, _)| k == n)
                .map_or("", |(_, v)| v.as_str())
        };
        let granted: Vec<String> = match self.store.connector_account(PROVIDER, principal).await {
            Ok(Some(a)) if a.state.dispatchable() => a
                .granted_scopes
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
            Ok(_) => return Err((false, "connector_not_connected")),
            Err(_) => return Err((false, "store_unavailable")),
        };
        const LIST: &str = "/gmail/v1/users/me/messages";
        const DRAFTS: &str = "/gmail/v1/users/me/drafts";
        GOOGLE
            .check_call(
                "gmail.messages.list",
                "gmail.googleapis.com",
                LIST,
                &granted,
            )
            .map_err(|_| (false, "mail_read_not_granted"))?;
        GOOGLE
            .check_call(
                "gmail.drafts.create",
                "gmail.googleapis.com",
                DRAFTS,
                &granted,
            )
            .map_err(|_| (false, "mail_draft_not_granted"))?;
        let subject = get("subject").trim();
        if !jarvis_domain::mail::valid_search_subject(subject) || get("body").trim().is_empty() {
            return Err((false, "invalid_draft"));
        }
        let token = self
            .access_token(principal)
            .await
            .map_err(|_| (false, "no_access_token"))?;
        let fetch = |path: String| {
            let ep = self.api("gmail.googleapis.com", path, &token);
            async move {
                get_text(&ep, 256 * 1024)
                    .await
                    .map_err(|_| (false, "mail_unreachable"))
            }
        };
        let (status, text) = fetch(format!(
            "{LIST}?maxResults=5&q={}",
            enc(&format!("subject:\"{subject}\""))
        ))
        .await?;
        if status == 401 {
            let f = oauth::classify_failure(401, &text, None);
            let _ = self.apply(principal, Event::Failed(f), describe(f)).await;
            return Err((false, "reauthorization_needed"));
        }
        if status != 200 {
            return Err((false, "mail_unreachable"));
        }
        let list: serde_json::Value =
            serde_json::from_str(&text).map_err(|_| (false, "mail_unreachable"))?;
        let want = jarvis_domain::mail::base_subject(subject).to_lowercase();
        let mut found = None;
        for m in list["messages"].as_array().into_iter().flatten().take(5) {
            let Some(id) = m["id"]
                .as_str()
                .filter(|i| i.bytes().all(|b| b.is_ascii_alphanumeric()))
            else {
                continue;
            };
            let (st, body) = fetch(format!(
                "{LIST}/{id}?format=metadata&metadataHeaders=From&metadataHeaders=Subject&metadataHeaders=Message-ID&metadataHeaders=Reply-To"
            ))
            .await?;
            if st != 200 {
                continue;
            }
            let Ok(msg) = serde_json::from_str::<serde_json::Value>(&body) else {
                continue;
            };
            let header = |n: &str| {
                msg["payload"]["headers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|h| {
                        h["name"]
                            .as_str()
                            .is_some_and(|x| x.eq_ignore_ascii_case(n))
                    })
                    .and_then(|h| h["value"].as_str())
                    .unwrap_or("")
                    .to_owned()
            };
            if jarvis_domain::mail::base_subject(&header("Subject")).to_lowercase() != want {
                continue;
            }
            let reply_to = header("Reply-To");
            let who = if reply_to.is_empty() {
                header("From")
            } else {
                reply_to
            };
            if let (Some(to), Some(thread)) = (
                jarvis_domain::mail::sender_address(&who),
                msg["threadId"]
                    .as_str()
                    .filter(|t| t.bytes().all(|b| b.is_ascii_alphanumeric())),
            ) {
                found = Some((to, thread.to_owned(), header("Message-ID")));
                break;
            }
        }
        let (to, thread, message_id) = found.ok_or((false, "conversation_not_found"))?;
        let raw = jarvis_domain::mail::reply_raw(
            &to,
            &jarvis_domain::mail::reply_subject(subject),
            get("body"),
            &message_id,
        )
        .ok_or((false, "invalid_draft"))?;
        let body = serde_json::json!({"message": {"raw": raw, "threadId": thread}});
        self.inc("connectors.writes");
        let ep = self.api("gmail.googleapis.com", DRAFTS.to_owned(), &token);
        let (status, text) = post_json_text(&ep, &body.to_string(), 64 * 1024)
            .await
            .map_err(|_| (true, "not_confirmed"))?;
        match status {
            200 | 201 => Ok(format!(
                "Bozza di risposta salvata in Gmail per {}. Non è stata inviata.",
                clip(&to, 120)
            )),
            401 => {
                let f = oauth::classify_failure(401, &text, None);
                let _ = self.apply(principal, Event::Failed(f), describe(f)).await;
                Err((false, "reauthorization_needed"))
            }
            403 => Err((false, "google_denied")),
            400 => Err((false, "google_rejected_the_fields")),
            s if s >= 500 => Err((true, "google_error_not_confirmed")),
            _ => Err((false, "google_refused")),
        }
    }

    /// Whether the owner connected Gmail with the permission to store drafts.
    pub(crate) async fn mail_draft_enabled(&self, principal: &str) -> bool {
        matches!(
            self.store.connector_account(PROVIDER, principal).await,
            Ok(Some(a)) if a.state.dispatchable()
                && a.granted_scopes
                    .split_whitespace()
                    .any(|s| s == "https://www.googleapis.com/auth/gmail.compose")
        )
    }

    /// Whether the owner connected Google Calendar with the permission to write events.
    pub(crate) async fn calendar_write_enabled(&self, principal: &str) -> bool {
        matches!(
            self.store.connector_account(PROVIDER, principal).await,
            Ok(Some(a)) if a.state.dispatchable()
                && a.granted_scopes
                    .split_whitespace()
                    .any(|s| s == "https://www.googleapis.com/auth/calendar.events")
        )
    }

    pub(crate) async fn read_google(
        &self,
        principal: &str,
        op: &str,
        limit: usize,
    ) -> Result<ReadResponse, Status> {
        let acct = self
            .store
            .connector_account(PROVIDER, principal)
            .await
            .map_err(|e| unavailable(&e))?
            .filter(|a| a.state.dispatchable())
            .ok_or_else(|| Status::failed_precondition("il connettore non è collegato"))?;
        let _ = acct;
        let token = self.access_token(principal).await?;
        let mut items = Vec::new();
        match op {
            "gmail.messages.list" => {
                let list = self
                    .api_get(
                        principal,
                        op,
                        "gmail.googleapis.com",
                        format!("/gmail/v1/users/me/messages?maxResults={limit}&labelIds=INBOX"),
                        &token,
                    )
                    .await?;
                for m in list["messages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(limit)
                {
                    let Some(id) = m["id"]
                        .as_str()
                        .filter(|i| i.bytes().all(|b| b.is_ascii_alphanumeric()))
                    else {
                        continue;
                    };
                    let msg = self
                        .api_get(
                            principal,
                            op,
                            "gmail.googleapis.com",
                            format!("/gmail/v1/users/me/messages/{id}?format=metadata&metadataHeaders=Subject&metadataHeaders=From&metadataHeaders=Date"),
                            &token,
                        )
                        .await?;
                    let header = |n: &str| {
                        msg["payload"]["headers"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .find(|h| {
                                h["name"]
                                    .as_str()
                                    .is_some_and(|x| x.eq_ignore_ascii_case(n))
                            })
                            .and_then(|h| h["value"].as_str())
                            .unwrap_or("")
                            .to_owned()
                    };
                    items.push(ReadItem {
                        title: clip(&header("Subject"), 200),
                        subtitle: clip(&header("From"), 200),
                        when: clip(&header("Date"), 64),
                        detail: clip(msg["snippet"].as_str().unwrap_or(""), 240),
                    });
                }
            }
            "calendar.events.list" => {
                let t = self.clock.now().to_offset(time::UtcOffset::UTC);
                let now = format!(
                    "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
                    t.year(),
                    u8::from(t.month()),
                    t.day(),
                    t.hour(),
                    t.minute(),
                    t.second()
                );
                let ev = self
                    .api_get(
                        principal,
                        op,
                        "www.googleapis.com",
                        format!(
                            "/calendar/v3/calendars/primary/events?maxResults={limit}&singleEvents=true&orderBy=startTime&timeMin={}",
                            enc(&now)
                        ),
                        &token,
                    )
                    .await?;
                for e in ev["items"].as_array().into_iter().flatten().take(limit) {
                    let when = e["start"]["dateTime"]
                        .as_str()
                        .or_else(|| e["start"]["date"].as_str())
                        .unwrap_or("");
                    items.push(ReadItem {
                        title: clip(e["summary"].as_str().unwrap_or("(senza titolo)"), 200),
                        subtitle: clip(e["location"].as_str().unwrap_or(""), 200),
                        when: clip(when, 64),
                        detail: String::new(),
                    });
                }
            }
            _ => return Err(Status::invalid_argument("unknown operation")),
        }
        let note = if items.is_empty() {
            "Nessun elemento.".to_owned()
        } else {
            String::new()
        };
        Ok(ReadResponse { items, note })
    }
}

#[tonic::async_trait]
impl ConnectorService for Svc {
    async fn import_client(
        &self,
        req: Request<ImportClientRequest>,
    ) -> Result<Response<ConnectorStatus>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "connector.import")
            .await?;
        let r = req.into_inner();
        provider(&r.provider)?;
        // The refusal reason is generic: the file is never echoed back or logged.
        let c = oauth::parse_desktop_client(&r.client_json)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let normalized = serde_json::json!({"installed": {
            "client_id": c.client_id, "client_secret": c.client_secret, "project_id": c.project_id,
            "auth_uri": oauth::GOOGLE_AUTH_URI, "token_uri": oauth::GOOGLE_TOKEN_URI, "redirect_uris": ["http://localhost"]
        }}).to_string();
        let a = self
            .0
            .store
            .connector_set_client(PROVIDER, &principal, &normalized, self.0.clock.now())
            .await
            .map_err(|e| match e {
                jarvis_store::StoreError::Corrupt("client import not allowed in this state") => {
                    Status::failed_precondition("disconnect before importing a new client")
                }
                other => unavailable(&other),
            })?;
        self.0.inc("connectors.client_imported");
        Ok(Response::new(status_of(Some(&a))))
    }

    async fn begin_auth(
        &self,
        req: Request<BeginAuthRequest>,
    ) -> Result<Response<BeginAuthResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "connector.auth")
            .await?;
        let r = req.into_inner();
        provider(&r.provider)?;
        let d = &self.0;
        let client = d.client_of(&principal).await?;
        let mut scopes: Vec<String> = vec!["openid".into()];
        if r.operations.is_empty() {
            scopes = GOOGLE.scopes.iter().map(|s| (*s).to_owned()).collect();
        } else {
            for op in &r.operations {
                let o = GOOGLE
                    .operations
                    .iter()
                    .find(|o| o.name == op)
                    .ok_or_else(|| Status::invalid_argument("unknown operation"))?;
                if !scopes.iter().any(|s| s == o.scope) {
                    scopes.push(o.scope.to_owned());
                }
            }
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|_| Status::unavailable("no loopback port available"))?;
        let port = listener
            .local_addr()
            .map_err(|_| Status::internal("loopback address"))?
            .port();
        let redirect = format!("http://127.0.0.1:{port}/cb");
        let pkce = oauth::Pkce::from_random(&random::<32>()?);
        let state = oauth::b64url(&random::<24>()?);
        d.apply(&principal, Event::BeginAuth, "waiting for the browser")
            .await?;
        d.store
            .connector_set_requested(PROVIDER, &principal, &scopes.join(" "), d.clock.now())
            .await
            .map_err(|e| unavailable(&e))?;
        let now = d.clock.now().unix_timestamp();
        d.oauth_pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .start(
                state.clone(),
                Pending {
                    verifier: pkce.verifier.clone(),
                    redirect_uri: redirect.clone(),
                    scopes: scopes.clone(),
                    started: now,
                },
                now,
            );
        let url = oauth::authorization_url(&client, &scopes, &state, &pkce.challenge, &redirect);
        tokio::spawn(Arc::clone(d).serve_redirect(principal, listener));
        Ok(Response::new(BeginAuthResponse {
            authorization_url: url,
            expires_at: now + 300,
        }))
    }

    async fn status(
        &self,
        req: Request<ConnectorStatusRequest>,
    ) -> Result<Response<ConnectorStatusResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "connector.read")
            .await?;
        let a = self
            .0
            .store
            .connector_account(PROVIDER, &principal)
            .await
            .map_err(|e| unavailable(&e))?;
        Ok(Response::new(ConnectorStatusResponse {
            connectors: vec![status_of(a.as_ref())],
        }))
    }

    async fn refresh(
        &self,
        req: Request<RefreshRequest>,
    ) -> Result<Response<ConnectorStatus>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "connector.auth")
            .await?;
        provider(&req.get_ref().provider)?;
        let a = self.0.refresh(&principal).await?;
        Ok(Response::new(status_of(Some(&a))))
    }

    async fn check_call(
        &self,
        req: Request<CheckCallRequest>,
    ) -> Result<Response<CheckCallResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "connector.read")
            .await?;
        let r = req.into_inner();
        provider(&r.provider)?;
        let a = self
            .0
            .store
            .connector_account(PROVIDER, &principal)
            .await
            .map_err(|e| unavailable(&e))?;
        let deny = |reason: String| {
            Ok(Response::new(CheckCallResponse {
                allowed: false,
                reason,
            }))
        };
        let Some(a) = a else {
            return deny("connector is UNCONFIGURED".into());
        };
        if !a.state.dispatchable() {
            return deny(format!("connector is {}", a.state.as_str()));
        }
        let granted: Vec<String> = a
            .granted_scopes
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        match GOOGLE.check_call(&r.operation, &r.host, &r.path, &granted) {
            Ok(_) => Ok(Response::new(CheckCallResponse {
                allowed: true,
                reason: String::new(),
            })),
            Err(b) => deny(b.to_string()),
        }
    }

    async fn read(&self, req: Request<ReadRequest>) -> Result<Response<ReadResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "connector.read")
            .await?;
        let r = req.into_inner();
        provider(&r.provider)?;
        let limit = if r.limit == 0 {
            5
        } else {
            (r.limit as usize).min(10)
        };
        Ok(Response::new(
            self.0.read_google(&principal, &r.operation, limit).await?,
        ))
    }

    async fn disconnect(
        &self,
        req: Request<DisconnectRequest>,
    ) -> Result<Response<ConnectorStatus>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "connector.disconnect")
            .await?;
        let r = req.into_inner();
        provider(&r.provider)?;
        let d = &self.0;
        // Best-effort revocation at the provider; the owner is told when it could not be done.
        let mut note = String::new();
        if let Ok(Some(tokens)) = d.store.connector_tokens(PROVIDER, &principal).await
            && let Some(rt) = serde_json::from_str::<serde_json::Value>(&tokens)
                .ok()
                .and_then(|v| {
                    v.get("refresh_token")
                        .and_then(|t| t.as_str().map(str::to_owned))
                })
        {
            let ep = d.token_endpoint(Some("/revoke"));
            note = match post_form(&ep, &oauth::form(&[("token", &rt)]), 16 * 1024).await {
                Ok((200, _, _)) => "revoked at the provider".into(),
                _ => "could not revoke at the provider: remove access at myaccount.google.com/permissions".into(),
            };
        }
        let a = d.apply(&principal, Event::OwnerDisconnect, &note).await?;
        let a = if r.forget_client {
            d.store
                .connector_forget_client(PROVIDER, &principal, d.clock.now())
                .await
                .map_err(|e| unavailable(&e))?;
            d.store
                .connector_account(PROVIDER, &principal)
                .await
                .map_err(|e| unavailable(&e))?
                .unwrap_or(a)
        } else {
            a
        };
        Ok(Response::new(status_of(Some(&a))))
    }
}

/// Remote view of this service: reads pass to the normal handlers (default-deny policy, the device acts only as itself); every
/// other call is refused before any policy is consulted (ADR-029).
#[derive(Clone)]
pub(crate) struct ReadOnlyConnector(pub(crate) Svc);

#[tonic::async_trait]
impl jarvis_contracts::v1::connector_service_server::ConnectorService for ReadOnlyConnector {
    async fn import_client(
        &self,
        _: tonic::Request<jarvis_contracts::v1::ImportClientRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::ConnectorStatus>, tonic::Status> {
        Err(tonic::Status::permission_denied(
            "connectors can only be changed on the Core host",
        ))
    }

    async fn begin_auth(
        &self,
        _: tonic::Request<jarvis_contracts::v1::BeginAuthRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::BeginAuthResponse>, tonic::Status> {
        Err(tonic::Status::permission_denied(
            "connectors can only be changed on the Core host",
        ))
    }

    async fn status(
        &self,
        req: tonic::Request<jarvis_contracts::v1::ConnectorStatusRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::ConnectorStatusResponse>, tonic::Status> {
        <Svc as jarvis_contracts::v1::connector_service_server::ConnectorService>::status(
            &self.0, req,
        )
        .await
    }

    async fn refresh(
        &self,
        _: tonic::Request<jarvis_contracts::v1::RefreshRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::ConnectorStatus>, tonic::Status> {
        Err(tonic::Status::permission_denied(
            "connectors can only be changed on the Core host",
        ))
    }

    async fn check_call(
        &self,
        _: tonic::Request<jarvis_contracts::v1::CheckCallRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::CheckCallResponse>, tonic::Status> {
        Err(tonic::Status::permission_denied(
            "connectors can only be changed on the Core host",
        ))
    }

    async fn disconnect(
        &self,
        _: tonic::Request<jarvis_contracts::v1::DisconnectRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::ConnectorStatus>, tonic::Status> {
        Err(tonic::Status::permission_denied(
            "connectors can only be changed on the Core host",
        ))
    }

    async fn read(
        &self,
        _: tonic::Request<jarvis_contracts::v1::ReadRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::ReadResponse>, tonic::Status> {
        Err(tonic::Status::permission_denied(
            "connectors can only be changed on the Core host",
        ))
    }
}
