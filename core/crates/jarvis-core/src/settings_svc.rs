//! `SettingsService` (ADR-048): a paired device asks for a setting to change on the Core's host. The Core never applies the change.
//! It validates the request and writes it, as a 0600 file, into an inbox directory that the host app watches; the owner approves
//! (or refuses) it there. What the device may read is a snapshot the host app publishes (no secret in it).

use std::path::{Path, PathBuf};

use jarvis_contracts::v1::{
    SettingsChangeRequest, SettingsChangeResponse, SettingsGetRequest, SettingsSnapshot,
    settings_service_server::SettingsService,
};
use tonic::{Request, Response, Status};
use uuid::Uuid;

use crate::service::Svc;

/// Pending requests the inbox holds at most: a stuck or hostile device cannot fill the disk.
const MAX_PENDING: usize = 8;
const MAX_TOKEN: usize = 512;
const MAX_PATH: usize = 1024;

fn inbox_of(s: &Svc) -> Result<PathBuf, Status> {
    s.0.settings_inbox
        .get()
        .cloned()
        .ok_or_else(|| Status::failed_precondition("settings are not managed by a host app"))
}

fn pending(dir: &Path) -> usize {
    std::fs::read_dir(dir.join("requests")).map_or(0, |d| {
        d.filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .count()
    })
}

/// Checks a request without touching the disk. Pure.
pub(crate) fn validate(r: &SettingsChangeRequest) -> Result<(), &'static str> {
    let clean = |s: &str| !s.chars().any(char::is_control);
    match r.kind.as_str() {
        "workspace" => {
            let p = r.workspace.trim();
            if p.is_empty() || p.len() > MAX_PATH || !clean(p) {
                return Err("a workspace path is required");
            }
            if !Path::new(p).is_absolute()
                || p == "/"
                || Path::new(p).components().any(|c| c.as_os_str() == "..")
            {
                return Err(
                    "the workspace must be an absolute path without '..' (and not the root)",
                );
            }
        }
        "telegram" => {
            if r.enabled {
                let ids: Vec<&str> = r
                    .telegram_ids
                    .split([',', ' '])
                    .filter(|s| !s.is_empty())
                    .collect();
                if ids.is_empty() || !ids.iter().all(|i| i.parse::<i64>().is_ok_and(|n| n > 0)) {
                    return Err("telegram needs one or more numeric ids");
                }
            }
            if r.token.len() > MAX_TOKEN || !clean(&r.token) {
                return Err("the token is not valid");
            }
        }
        "github" => {
            if r.enabled {
                let u = r.github_user.trim();
                if u.is_empty()
                    || u.len() > 39
                    || !u.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                {
                    return Err("github needs the login name of the one account");
                }
            }
            if r.token.len() > MAX_TOKEN || !clean(&r.token) {
                return Err("the token is not valid");
            }
        }
        "weather" => {}
        _ => return Err("unknown setting"),
    }
    Ok(())
}

#[tonic::async_trait]
impl SettingsService for Svc {
    async fn get(
        &self,
        req: Request<SettingsGetRequest>,
    ) -> Result<Response<SettingsSnapshot>, Status> {
        self.authorize_principal(&req, |r| r.principal_id.clone(), "settings.read")
            .await?;
        let dir = inbox_of(self)?;
        let pending_requests = u32::try_from(pending(&dir)).unwrap_or(u32::MAX);
        let Ok(text) = std::fs::read_to_string(dir.join("state.json")) else {
            return Ok(Response::new(SettingsSnapshot {
                pending_requests,
                ..Default::default()
            }));
        };
        let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_owned();
        let b = |k: &str| {
            v.get(k)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
        };
        Ok(Response::new(SettingsSnapshot {
            published: true,
            workspace: s("workspace"),
            telegram_active: b("telegram_active"),
            telegram_has_token: b("telegram_has_token"),
            telegram_ids: s("telegram_ids"),
            github_active: b("github_active"),
            github_has_token: b("github_has_token"),
            github_user: s("github_user"),
            weather_enabled: b("weather_enabled"),
            pending_requests,
        }))
    }

    async fn request(
        &self,
        req: Request<SettingsChangeRequest>,
    ) -> Result<Response<SettingsChangeResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "settings.request")
            .await?;
        let r = req.into_inner();
        validate(&r).map_err(Status::invalid_argument)?;
        let dir = inbox_of(self)?;
        let requests = dir.join("requests");
        std::fs::create_dir_all(&requests)
            .map_err(|_| Status::unavailable("the settings inbox is not writable"))?;
        if pending(&dir) >= MAX_PENDING {
            return Err(Status::resource_exhausted(
                "too many settings requests are waiting for the owner",
            ));
        }
        let id = Uuid::new_v4().to_string();
        let body = serde_json::json!({
            "id": id,
            "principal": principal,
            "kind": r.kind,
            "workspace": r.workspace.trim(),
            "token": r.token,
            "telegram_ids": r.telegram_ids.trim(),
            "github_user": r.github_user.trim(),
            "enabled": r.enabled,
        });
        write_private(
            &requests.join(format!("{id}.json")),
            body.to_string().as_bytes(),
        )
        .map_err(|_| Status::unavailable("the settings inbox is not writable"))?;
        Ok(Response::new(SettingsChangeResponse {
            request_id: id,
            status: "pending_owner_approval".into(),
        }))
    }
}

/// Creates the file readable by the owner only (mode 0600 on Unix), refusing to overwrite.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)?.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(kind: &str) -> SettingsChangeRequest {
        SettingsChangeRequest {
            kind: kind.into(),
            ..Default::default()
        }
    }

    #[test]
    fn requests_are_checked_before_anything_is_written() {
        assert!(validate(&req("nope")).is_err());
        let mut w = req("workspace");
        assert!(validate(&w).is_err());
        for bad in ["relative/dir", "/", "/a/../b", "/a\nb"] {
            w.workspace = bad.into();
            assert!(validate(&w).is_err(), "{bad}");
        }
        w.workspace = "/Users/me/Progetti".into();
        assert!(validate(&w).is_ok());

        let mut t = req("telegram");
        t.enabled = true;
        assert!(validate(&t).is_err());
        t.telegram_ids = "12345, 678".into();
        assert!(validate(&t).is_ok());
        t.telegram_ids = "12x".into();
        assert!(validate(&t).is_err());
        t.telegram_ids = "1".into();
        t.token = "a\nb".into();
        assert!(validate(&t).is_err());

        let mut g = req("github");
        g.enabled = true;
        assert!(validate(&g).is_err());
        g.github_user = "octo-cat".into();
        assert!(validate(&g).is_ok());
        g.github_user = "octo/cat".into();
        assert!(validate(&g).is_err());
        assert!(validate(&req("weather")).is_ok());
    }
}
