//! `wiki.search` (ADR-044): read-only Wikipedia search. Same rules as the weather lookup: the
//! destination must be registered and enabled by the owner, the decision is audited before any
//! byte is sent, and only the (redacted) search phrase leaves the machine.

use jarvis_domain::{DataClass, wiki};

use crate::Daemon;
use crate::egress::{EgressError, approve_on};
use crate::http::{self, Endpoint};

/// Purpose the connector is registered for.
pub const PURPOSE: &str = "wiki";
/// Host.
pub const HOST: &str = "it.wikipedia.org";
/// What the owner acknowledges.
pub const NOTICE: &str = "Wikipedia receives the search phrase you ask about and your IP address. It needs no account or key.";

impl Daemon {
    pub(crate) async fn wiki_now(&self, query: &str) -> Result<String, &'static str> {
        self.wiki_with(HOST, 443, true, query).await
    }

    /// Searches `host`; read-only, and on any refusal nothing was sent.
    ///
    /// # Errors
    /// A short, stable reason.
    pub async fn wiki_with(
        &self,
        host: &str,
        port: u16,
        tls: bool,
        query: &str,
    ) -> Result<String, &'static str> {
        if !wiki::valid_query(query) {
            return Err("invalid_query");
        }
        let cleared = approve_on(
            self,
            host,
            port,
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
            host: host.to_owned(),
            port,
            path: format!(
                "/w/api.php?action=query&list=search&srlimit=3&format=json&utf8=1&srsearch={}",
                jarvis_domain::weather::encode_query(&q)
            ),
            tls,
            api_key: None,
        };
        let (status, body) = http::get_text(&ep, 64 * 1024)
            .await
            .map_err(|_| "search_unavailable")?;
        if status != 200 {
            return Err("search_unavailable");
        }
        let found = wiki::parse_results(&body);
        if found.is_empty() {
            return Err("no_results");
        }
        Ok(wiki::render(&found))
    }
}
