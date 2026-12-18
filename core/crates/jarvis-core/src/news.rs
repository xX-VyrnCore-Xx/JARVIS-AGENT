//! `news.headlines` (ADR-044): the front-page headlines of one registered RSS feed (ANSA, "for personal use only", which is
//! this single-owner assistant). Same rules as the other lookups: registered and enabled by the owner, audited before any
//! byte is sent; nothing about the owner leaves except the request itself.

use jarvis_domain::{DataClass, news};

use crate::Daemon;
use crate::egress::{EgressError, approve_on};
use crate::http::{self, Endpoint};

/// Purpose the connector is registered for.
pub const PURPOSE: &str = "news";
/// Host.
pub const HOST: &str = "www.ansa.it";
/// Feed path.
pub const PATH: &str = "/sito/ansait_rss.xml";
/// What the owner acknowledges.
pub const NOTICE: &str = "ANSA receives a request for its public RSS feed and your IP address. The feed is offered for personal use only; JARVIS shows five titles and never republishes them.";

impl Daemon {
    pub(crate) async fn news_now(&self) -> Result<String, &'static str> {
        self.news_with(HOST, 443, true).await
    }

    /// Reads the feed from `host`; read-only, and on any refusal nothing was sent.
    ///
    /// # Errors
    /// A short, stable reason.
    pub async fn news_with(
        &self,
        host: &str,
        port: u16,
        tls: bool,
    ) -> Result<String, &'static str> {
        approve_on(
            self,
            host,
            port,
            PURPOSE,
            Some(DataClass::Public),
            &["headlines"],
        )
        .await
        .map_err(|e| match e {
            EgressError::Denied(_) => "egress_denied",
            EgressError::Unavailable => "egress_unavailable",
            EgressError::Transport => "egress_transport",
        })?;
        let ep = Endpoint {
            host: host.to_owned(),
            port,
            path: PATH.to_owned(),
            tls,
            api_key: None,
        };
        let (status, body) = http::get_text(&ep, 512 * 1024)
            .await
            .map_err(|_| "news_unavailable")?;
        if status != 200 {
            return Err("news_unavailable");
        }
        let titles = news::parse_titles(&body, 5);
        if titles.is_empty() {
            return Err("no_results");
        }
        Ok(news::render(&titles, "ANSA"))
    }
}
