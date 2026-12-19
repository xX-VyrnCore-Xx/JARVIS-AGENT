//! GitHub connector (ADR-045): reads (`github.repos.list`, `github.issues.list`, `github.pulls.list`) and writes the owner
//! approves one by one (`github.repo.create`, `github.issue.create`, `github.issue.comment`, `github.issue.close`,
//! `github.pull.close`, `github.pull.merge`). There is deliberately no delete, push or settings tool.
//!
//! Rules that hold for every call:
//! - the destination `api.github.com` must be registered and enabled by the owner, and every call is decided and audited by
//!   the egress policy before a byte is sent;
//! - only repositories of the one configured login are ever named (checked in the domain, before the network);
//! - the free text of a write is screened by the gateway; if screening would change it, the write is refused, so what is
//!   sent is exactly what the owner approved;
//! - the token lives in a 0600 file the owner's app wrote, is read once at start-up, never logged, never put in a
//!   proposal, a preview, an audit row or an error.

use std::path::Path;

use jarvis_domain::{DataClass, github as gh};

use crate::Daemon;
use crate::egress::{EgressError, approve_on};
use crate::http::{self, Endpoint};

/// The purpose the destination is registered for.
pub const PURPOSE: &str = "github";
/// The API host.
pub const HOST: &str = "api.github.com";
/// What the owner acknowledges when enabling the connector.
pub const NOTICE: &str = "GitHub receives the repository names, issue and pull request numbers and the texts you approve, together with your access token. Writes are made only after you approve each one; the token never leaves this computer except to GitHub.";

const MAX_BODY: usize = 256 * 1024;

/// What the connector needs to act: the token, the one login it acts for, and where to reach the API (tests use loopback).
#[derive(Clone)]
pub struct Github {
    token: String,
    owner: String,
    host: String,
    port: u16,
    tls: bool,
}

impl std::fmt::Debug for Github {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Github")
            .field("token", &"<redacted>")
            .field("owner", &self.owner)
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

impl Github {
    /// The real GitHub API.
    ///
    /// # Errors
    /// The login is not a GitHub login, or the token is unusable.
    pub fn new(token: &str, owner: &str) -> Result<Self, &'static str> {
        Self::with_endpoint(token, owner, HOST, 443, true)
    }

    /// Any endpoint; tests point it at a loopback server.
    ///
    /// # Errors
    /// The login is not a GitHub login, or the token is unusable.
    pub fn with_endpoint(
        token: &str,
        owner: &str,
        host: &str,
        port: u16,
        tls: bool,
    ) -> Result<Self, &'static str> {
        let token = token.trim();
        if !gh::valid_owner(owner) {
            return Err("the GitHub login is not valid");
        }
        if token.len() < 8 || token.len() > 255 || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("the GitHub token is not usable");
        }
        Ok(Self {
            token: token.to_owned(),
            owner: owner.to_owned(),
            host: host.to_owned(),
            port,
            tls,
        })
    }

    /// Reads the token from `path`, which must not be readable by group or others.
    ///
    /// # Errors
    /// The file cannot be read, is readable by others, or holds no usable token.
    pub fn from_file(path: &Path, owner: &str) -> Result<Self, String> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(path)
                .map_err(|e| format!("GitHub token file: {e}"))?
                .permissions()
                .mode();
            if mode & 0o077 != 0 {
                return Err(
                    "GitHub token file must not be readable by group or others (chmod 600)".into(),
                );
            }
        }
        let text = std::fs::read_to_string(path).map_err(|e| format!("GitHub token file: {e}"))?;
        Self::new(&text, owner).map_err(str::to_owned)
    }

    /// The same connector aimed at another endpoint (a test seam; the token is kept).
    #[must_use]
    pub fn at(mut self, host: &str, port: u16, tls: bool) -> Self {
        host.clone_into(&mut self.host);
        self.port = port;
        self.tls = tls;
        self
    }

    /// The login this connector acts for.
    #[must_use]
    pub fn owner(&self) -> &str {
        &self.owner
    }

    fn endpoint(&self, path: String) -> Endpoint {
        Endpoint {
            host: self.host.clone(),
            port: self.port,
            path,
            tls: self.tls,
            api_key: Some(self.token.clone()),
        }
    }
}

fn why(e: &EgressError) -> &'static str {
    match e {
        EgressError::Denied(_) => "egress_denied",
        EgressError::Unavailable => "egress_unavailable",
        EgressError::Transport => "egress_transport",
    }
}

fn arg(args: &[(String, String)], name: &str) -> String {
    args.iter()
        .find(|(k, _)| k == name)
        .map_or_else(String::new, |(_, v)| v.clone())
}

/// Whether the arguments of a GitHub tool are acceptable for the connector configured on `d`. Used when proposing, so an
/// invalid or foreign repository is refused before the owner is asked.
pub(crate) fn args_valid(d: &Daemon, tool: &str, args: &[(String, String)]) -> bool {
    d.github
        .get()
        .is_some_and(|g| gh::args_ok(tool, g.owner(), &|n| arg(args, n)))
}

impl Daemon {
    /// Installs the GitHub connector. Idempotent: the first configuration stays.
    pub fn set_github(&self, g: Github) -> bool {
        self.github.set(g).is_ok()
    }

    /// Whether a GitHub token is configured (the chat tells the model about the write tools only then).
    pub(crate) fn github_enabled(&self) -> bool {
        self.github.get().is_some()
    }

    /// One read. Read-only; on any refusal nothing was sent.
    ///
    /// # Errors
    /// A short, stable reason.
    pub async fn github_read(
        &self,
        tool: &str,
        args: &[(String, String)],
    ) -> Result<String, &'static str> {
        let g = self.github.get().ok_or("github_not_configured")?;
        if !gh::args_ok(tool, g.owner(), &|n| arg(args, n)) {
            return Err("invalid_arguments");
        }
        let repo = arg(args, "repo");
        let path = match tool {
            "github.repos.list" => {
                "/user/repos?per_page=10&sort=pushed&affiliation=owner".to_owned()
            }
            "github.issues.list" => format!("/repos/{repo}/issues?state=open&per_page=30"),
            "github.pulls.list" => format!("/repos/{repo}/pulls?state=open&per_page=10"),
            _ => return Err("unknown_tool"),
        };
        approve_on(
            self,
            &g.host,
            g.port,
            PURPOSE,
            Some(DataClass::Internal),
            &[tool],
        )
        .await
        .map_err(|e| why(&e))?;
        let (status, body) = http::request_text(&g.endpoint(path), "GET", None, MAX_BODY)
            .await
            .map_err(|_| "github_unavailable")?;
        match status {
            200 => {}
            401 => return Err("github_token_rejected"),
            403 => return Err("github_denied"),
            404 => return Err("github_not_found"),
            _ => return Err("github_unavailable"),
        }
        let text = match tool {
            "github.repos.list" => gh::render_repos(&body),
            "github.issues.list" => gh::render_items(&body, true, "Issue"),
            _ => gh::render_items(&body, false, "Pull request"),
        };
        if text.is_empty() {
            Err("github_unavailable")
        } else {
            Ok(text)
        }
    }

    /// A read of the repository `name` (or `owner/name`) typed by the owner: the configured login is added when missing.
    ///
    /// # Errors
    /// A short, stable reason.
    pub async fn github_read_named(&self, tool: &str, name: &str) -> Result<String, &'static str> {
        let g = self.github.get().ok_or("github_not_configured")?;
        let repo = if name.contains('/') {
            name.to_owned()
        } else {
            format!("{}/{name}", g.owner())
        };
        self.github_read(tool, &[("repo".to_owned(), repo)]).await
    }

    /// One write the owner approved for exactly these fields. `Err((unknown, why))` says whether the effect may
    /// nevertheless have happened. No call is repeated automatically.
    ///
    /// # Errors
    /// `(unknown, reason)`.
    pub async fn github_write(
        &self,
        tool: &str,
        args: &[(String, String)],
    ) -> Result<String, (bool, &'static str)> {
        let g = self.github.get().ok_or((false, "github_not_configured"))?;
        if !gh::args_ok(tool, g.owner(), &|n| arg(args, n)) {
            return Err((false, "invalid_arguments"));
        }
        let repo = arg(args, "repo");
        let number = arg(args, "number");
        // The texts that leave the machine: screened as a whole; any change means they are not what was approved.
        let texts: Vec<String> = match tool {
            "github.repo.create" => vec![arg(args, "name"), arg(args, "description")],
            "github.issue.create" => vec![arg(args, "title"), arg(args, "body")],
            "github.issue.comment" => vec![arg(args, "body")],
            _ => vec![tool.to_owned()],
        };
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let cleared = approve_on(
            self,
            &g.host,
            g.port,
            PURPOSE,
            Some(DataClass::Internal),
            &refs,
        )
        .await
        .map_err(|e| (false, why(&e)))?;
        if cleared.messages() != texts.as_slice() {
            return Err((false, "text_would_be_redacted"));
        }
        let (method, path, body) = match tool {
            "github.repo.create" => {
                let public = gh::visibility_is_public(&arg(args, "visibility")).unwrap_or(false);
                (
                    "POST",
                    "/user/repos".to_owned(),
                    serde_json::json!({
                        "name": arg(args, "name"),
                        "description": arg(args, "description"),
                        "private": !public,
                        "auto_init": false,
                    }),
                )
            }
            "github.issue.create" => (
                "POST",
                format!("/repos/{repo}/issues"),
                serde_json::json!({"title": arg(args, "title").trim(), "body": arg(args, "body")}),
            ),
            "github.issue.comment" => (
                "POST",
                format!("/repos/{repo}/issues/{number}/comments"),
                serde_json::json!({"body": arg(args, "body")}),
            ),
            "github.issue.close" => (
                "PATCH",
                format!("/repos/{repo}/issues/{number}"),
                serde_json::json!({"state": "closed", "state_reason": "completed"}),
            ),
            "github.pull.merge" => (
                "PUT",
                format!("/repos/{repo}/pulls/{number}/merge"),
                serde_json::json!({"merge_method": gh::merge_method(&arg(args, "method")).unwrap_or("merge")}),
            ),
            "github.pull.close" => (
                "PATCH",
                format!("/repos/{repo}/pulls/{number}"),
                serde_json::json!({"state": "closed"}),
            ),
            _ => return Err((false, "unknown_tool")),
        };
        self.inc("connectors.writes");
        let (status, text) = http::request_text(
            &g.endpoint(path),
            method,
            Some(&body.to_string()),
            64 * 1024,
        )
        .await
        .map_err(|_| (true, "not_confirmed"))?;
        match status {
            200 | 201 => {}
            401 => return Err((false, "github_token_rejected")),
            403 => return Err((false, "github_denied")),
            404 => return Err((false, "github_not_found")),
            405 | 409 => return Err((false, "github_not_mergeable")),
            410 => return Err((false, "github_gone")),
            422 => return Err((false, "github_rejected_the_fields")),
            s if s >= 500 => return Err((true, "github_error_not_confirmed")),
            _ => return Err((false, "github_refused")),
        }
        let url = gh::html_url(&text).unwrap_or_default();
        if tool == "github.pull.merge" {
            return if gh::merged(&text) {
                Ok(format!("Pull request {repo}#{number} unita."))
            } else {
                Err((true, "merge_not_confirmed"))
            };
        }
        match tool {
            "github.repo.create" => Ok(format!("Repository creato: {url}")),
            "github.issue.create" => Ok(format!("Issue creata: {url}")),
            "github.issue.comment" => Ok(format!("Commento pubblicato: {url}")),
            _ => {
                if gh::state_of(&text).as_deref() == Some("closed") {
                    Ok(format!("Chiusa: {url}"))
                } else {
                    Err((true, "state_not_confirmed"))
                }
            }
        }
    }
}
