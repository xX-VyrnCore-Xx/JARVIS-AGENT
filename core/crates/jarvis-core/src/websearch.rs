//! `web.search` (ADR-050): read-only web search through a keyed provider. The key is read from an owner-only file and is
//! only ever sent as the bearer of one request to the registered host; the destination must be registered and enabled by
//! the owner, the decision is audited before any byte is sent, and only the (redacted) search phrase leaves the machine.

use jarvis_domain::{DataClass, websearch, wiki};

use crate::Daemon;
use crate::egress::{EgressError, approve_on};
use crate::http::{self, Endpoint};

/// Purpose the connector is registered for.
pub const PURPOSE: &str = "websearch";
/// What the owner acknowledges.
pub const NOTICE: &str = "The search provider (Tavily) receives the search phrase you ask about, your IP address and your account key. Results are third-party text and are not verified.";

/// Where and with which key the search runs.
pub struct WebSearch {
    key: String,
    host: String,
    port: u16,
    tls: bool,
}

impl WebSearch {
    /// Reads the key from an owner-only file.
    ///
    /// # Errors
    /// The file is unreadable, exposed to group/others, or too short to be a key.
    pub fn from_file(path: &std::path::Path) -> Result<Self, String> {
        if jarvis_crypto::fsperm::is_exposed(path).map_err(|e| e.to_string())? {
            return Err(
                "the web search key file must not be readable by group or others (chmod 600)"
                    .into(),
            );
        }
        let key = std::fs::read_to_string(path)
            .map_err(|e| e.to_string())?
            .trim()
            .to_owned();
        if key.len() < 16 || key.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err("the web search key file does not hold a key".into());
        }
        Ok(Self {
            key,
            host: websearch::HOST.into(),
            port: 443,
            tls: true,
        })
    }

    /// Points the search at another host (loopback tests only).
    #[must_use]
    pub fn at(mut self, host: &str, port: u16, tls: bool) -> Self {
        self.host = host.to_owned();
        self.port = port;
        self.tls = tls;
        self
    }

    /// The host this search talks to.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The port.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Daemon {
    /// Installs the search (once).
    pub fn set_web_search(&self, w: WebSearch) {
        let _ = self.web_search.set(w);
    }

    /// Searches the web for `query`; read-only, and on any refusal nothing was sent.
    ///
    /// # Errors
    /// A short, stable reason.
    pub async fn web_search_now(&self, query: &str) -> Result<String, &'static str> {
        let w = self.web_search.get().ok_or("web_search_not_configured")?;
        if !wiki::valid_query(query) {
            return Err("invalid_query");
        }
        let cleared = approve_on(
            self,
            &w.host,
            w.port,
            PURPOSE,
            Some(DataClass::Internal),
            &[query.trim()],
        )
        .await
        .map_err(|e| match e {
            EgressError::Denied(_) => "egress_denied",
            EgressError::Unavailable => "egress_unavailable",
            EgressError::Transport => "egress_transport",
        })?;
        let q = cleared.messages().first().cloned().unwrap_or_default();
        if !wiki::valid_query(&q) {
            return Err("invalid_query");
        }
        let ep = Endpoint {
            host: w.host.clone(),
            port: w.port,
            path: "/search".to_owned(),
            tls: w.tls,
            api_key: Some(w.key.clone()),
        };
        let (status, body) = http::post_json_text(&ep, &websearch::request_body(&q), 256 * 1024)
            .await
            .map_err(|_| "search_unavailable")?;
        match status {
            200 => {}
            401 | 403 => return Err("web_search_key_rejected"),
            429 => return Err("web_search_quota"),
            _ => return Err("search_unavailable"),
        }
        let found = websearch::parse_results(&body);
        if found.is_empty() {
            return Err("no_results");
        }
        Ok(websearch::render(&found))
    }
}
