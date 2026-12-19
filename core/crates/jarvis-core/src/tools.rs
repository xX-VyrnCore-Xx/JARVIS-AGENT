//! `ToolService`: typed file tools behind one gate (REQ-TOOL-001..003, REQ-TOOL-005, REQ-EXE-001,
//! REQ-EXE-003, REQ-EXE-006).
//!
//! Gate order for every use: authenticate -> validate against the manifest -> confine the path ->
//! policy (`tool.<name>`) -> for writes a dry-run diff and an owner approval bound to the exact
//! arguments -> journal `RUNNING` -> apply atomically -> verify the postcondition by reading back.
//! A run is durable; arguments and file contents are never stored in it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use jarvis_contracts::v1::{
    ApproveRequest, ApproveResponse, CancelRunRequest, CancelRunResponse, ExecuteRequest,
    ExecuteResponse, ListRunsRequest, ListRunsResponse, ProposeRequest, ProposeResponse, RunInfo,
    tool_service_server::ToolService,
};
use jarvis_domain::tool::{self, Risk, SideEffect, ToolError, ToolManifest};
use jarvis_store::{AuditEvent, NewRun, action_digest};
use tonic::{Request, Response, Status};
use uuid::Uuid;

use crate::Daemon;
use crate::service::Svc;

/// A proposal waits in memory for approval and execution; after a restart it is gone and the caller
/// proposes again (the durable run row stays as the record).
pub(crate) struct Proposal {
    principal: String,
    tool: &'static ToolManifest,
    args: Vec<(String, String)>,
    created: Instant,
}

const PROPOSAL_TTL: Duration = Duration::from_secs(15 * 60);

fn arg<'a>(args: &'a [(String, String)], name: &str) -> &'a str {
    args.iter()
        .find(|(k, _)| k == name)
        .map_or("", |(_, v)| v.as_str())
}

fn bad(e: &ToolError) -> Status {
    Status::invalid_argument(e.to_string())
}

fn hex(d: &[u8; 32]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// Resolves `rel` inside `root` and refuses anything whose real location leaves it (symlinks included).
/// The file itself need not exist; its parent must, and must resolve inside the workspace.
fn resolve(root: &Path, rel: &str) -> Result<PathBuf, Status> {
    let lexical = tool::confine(root, rel).map_err(|e| bad(&e))?;
    let parent = lexical.parent().ok_or_else(|| bad(&ToolError::Escape))?;
    let real_parent = std::fs::canonicalize(parent)
        .map_err(|_| Status::not_found("parent directory does not exist"))?;
    let name = lexical.file_name().ok_or_else(|| bad(&ToolError::Escape))?;
    let real = real_parent.join(name);
    if !real.starts_with(root) {
        return Err(bad(&ToolError::Escape));
    }
    if let Ok(meta) = std::fs::symlink_metadata(&real)
        && meta.file_type().is_symlink()
    {
        return Err(Status::permission_denied("symbolic links are not followed"));
    }
    Ok(real)
}

/// Like `resolve`, but a read-only tool may name the workspace root itself as `.`: listing, measuring or searching the
/// whole workspace is not an escape. Anything that changes something still needs a path below the root.
fn resolve_for(root: &Path, rel: &str, m: &ToolManifest) -> Result<PathBuf, Status> {
    if m.side_effect == SideEffect::None && matches!(rel, "." | "./") {
        return Ok(root.to_path_buf());
    }
    if m.name == "fs.mkdir" {
        return resolve_creating(root, rel);
    }
    resolve(root, rel)
}

/// Like `resolve` for a folder that may need several new levels: the deepest existing ancestor must resolve inside the
/// workspace and every missing part is a plain name (nothing to follow, so no symbolic link can be met below it).
fn resolve_creating(root: &Path, rel: &str) -> Result<PathBuf, Status> {
    let lexical = tool::confine(root, rel).map_err(|e| bad(&e))?;
    let mut existing = lexical.as_path();
    let mut missing = Vec::new();
    while std::fs::symlink_metadata(existing).is_err() {
        missing.push(
            existing
                .file_name()
                .ok_or_else(|| bad(&ToolError::Escape))?
                .to_owned(),
        );
        existing = existing.parent().ok_or_else(|| bad(&ToolError::Escape))?;
    }
    let mut real =
        std::fs::canonicalize(existing).map_err(|_| Status::not_found("path does not resolve"))?;
    if !real.starts_with(root) {
        return Err(bad(&ToolError::Escape));
    }
    for name in missing.iter().rev() {
        real.push(name);
    }
    Ok(real)
}

/// Where `fs.delete` puts what it removes, inside the workspace: nothing is lost for good.
const TRASH: &str = ".cestino";

fn is_trash(root: &Path, p: &Path) -> bool {
    p.starts_with(root.join(TRASH))
}

/// What the owner reads before approving a folder change. Every path is shown as the owner typed it.
fn fs_preview(
    root: &Path,
    m: &ToolManifest,
    args: &[(String, String)],
    target: &Path,
) -> Result<String, Status> {
    if is_trash(root, target) {
        return Err(Status::permission_denied(
            "the trash folder is managed by JARVIS",
        ));
    }
    let rel = arg(args, "path");
    match m.name {
        "fs.mkdir" => Ok(format!("Crea la cartella {rel}\n")),
        "fs.move" => {
            let to = resolve(root, arg(args, "to"))?;
            if is_trash(root, &to) || to.starts_with(target) {
                return Err(Status::invalid_argument("the destination is not allowed"));
            }
            if std::fs::symlink_metadata(target).is_err() {
                return Err(Status::not_found("nothing at the source path"));
            }
            if std::fs::symlink_metadata(&to).is_ok() {
                return Err(Status::failed_precondition(
                    "the destination already exists",
                ));
            }
            Ok(format!("Sposta {rel}\n  in {}\n", arg(args, "to")))
        }
        "fs.delete" => {
            let meta = std::fs::symlink_metadata(target)
                .map_err(|_| Status::not_found("nothing at that path"))?;
            let what = if meta.is_dir() {
                let (items, cut) = walk(target, None);
                format!(
                    "la cartella {rel}/ con {}{} elementi",
                    items.len(),
                    if cut { "+" } else { "" }
                )
            } else {
                format!("il file {rel}")
            };
            Ok(format!(
                "Elimina {what}\nNon viene cancellato per sempre: va nel cestino del workspace ({TRASH}/) e si recupera con uno spostamento.\n"
            ))
        }
        _ => Err(Status::invalid_argument("unknown folder tool")),
    }
}

/// Largest file a tool will load into memory (REQ-TOOL-005): bigger files are refused for writes and
/// read only up to the output cap.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Reads at most `limit` bytes; the flag says the file was longer.
fn read_bounded(path: &Path, limit: u64) -> std::io::Result<(Vec<u8>, bool)> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut buf)?;
    let more = buf.len() as u64 > limit;
    buf.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    Ok((buf, more))
}

fn current_hash(path: &Path) -> Result<Option<String>, Status> {
    match read_bounded(path, MAX_FILE_BYTES) {
        Ok((_, true)) => Err(Status::failed_precondition(
            "file is too large for this tool",
        )),
        Ok((b, false)) => Ok(Some(tool::sha256_hex(&b))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(Status::failed_precondition("target cannot be read")),
    }
}

impl Daemon {
    /// Sets the directory where paired devices leave settings requests (ADR-048). Created here, owner-only.
    pub fn set_settings_inbox(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir.join("requests"))
            .map_err(|e| format!("settings inbox: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for d in [dir.to_path_buf(), dir.join("requests")] {
                std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700))
                    .map_err(|e| format!("settings inbox: {e}"))?;
            }
        }
        self.settings_inbox
            .set(dir.to_path_buf())
            .map_err(|_| "settings inbox already set".to_owned())
    }

    /// Fixes the workspace root all tools are confined to. Done once, at startup.
    pub fn set_workspace(&self, root: &Path) -> Result<(), String> {
        let real = std::fs::canonicalize(root).map_err(|e| format!("workspace: {e}"))?;
        if !real.is_dir() {
            return Err("workspace is not a directory".into());
        }
        self.workspace
            .set(real)
            .map_err(|_| "workspace already set".to_owned())
    }

    /// Emergency stop: effects that were in flight can no longer be confirmed by this process, so they
    /// become UNKNOWN_EFFECT (reported to the owner and settled by observation at the next start).
    /// Bounded to two seconds; returns how many runs were marked.
    pub(crate) async fn mark_unknown_effects(&self) -> u32 {
        let work = async {
            let mut n = 0u32;
            let Ok(open) = self.store.interrupted_tool_runs().await else {
                return 0;
            };
            for r in open.into_iter().filter(|r| r.state != "UNKNOWN_EFFECT") {
                if self
                    .store
                    .transition_tool_run(
                        r.run_id,
                        &r.state,
                        "UNKNOWN_EFFECT",
                        None,
                        Some("emergency stop while in flight"),
                        self.clock.now(),
                    )
                    .await
                    .is_ok()
                {
                    n += 1;
                }
            }
            n
        };
        let marked = tokio::time::timeout(Duration::from_secs(2), work)
            .await
            .unwrap_or(0);
        if marked > 0 {
            tracing::warn!(marked, "emergency stop left tool runs with unknown effects");
        }
        marked
    }

    /// `absent`, or the sha256 of the current content: what a proposal's author saw.
    pub(crate) fn file_state(&self, rel: &str) -> Result<String, Status> {
        let root = self
            .workspace
            .get()
            .ok_or_else(|| Status::failed_precondition("no workspace is configured"))?;
        Ok(current_hash(&resolve(root, rel)?)?.unwrap_or_else(|| "absent".to_owned()))
    }

    /// After a crash, runs left in RUNNING/VERIFYING are settled by observing the file system: the
    /// atomic rename means the target either has the approved content (effect happened) or it does not.
    pub async fn reconcile_tool_runs(&self) -> Result<usize, jarvis_store::StoreError> {
        let Some(root) = self.workspace.get() else {
            return Ok(0);
        };
        let now = self.clock.now();
        let mut settled = 0;
        for r in self.store.interrupted_tool_runs().await? {
            if r.tool.starts_with("device.") {
                // The effect happened on another machine: never guess, mark it for the owner.
                if r.state != "UNKNOWN_EFFECT" {
                    self.store
                        .transition_tool_run(
                            r.run_id,
                            &r.state,
                            "UNKNOWN_EFFECT",
                            None,
                            Some("restart while the device was working"),
                            now,
                        )
                        .await?;
                    settled += 1;
                }
                continue;
            }
            let observed = resolve(root, &r.target)
                .ok()
                .and_then(|p| current_hash(&p).ok().flatten());
            let (to, detail) = match (&observed, &r.expect_sha256) {
                (Some(o), Some(e)) if o == e => {
                    ("SUCCEEDED", "reconciled: approved content observed")
                }
                _ => ("FAILED", "reconciled: effect not applied"),
            };
            self.store
                .transition_tool_run(
                    r.run_id,
                    &r.state,
                    to,
                    observed.as_deref().filter(|_| to == "SUCCEEDED"),
                    Some(detail),
                    now,
                )
                .await?;
            settled += 1;
        }
        Ok(settled)
    }

    pub(crate) async fn run_audit(&self, actor: &str, run: Uuid, outcome: &str) {
        let ev = AuditEvent {
            actor,
            action: "tool.run",
            subject: &run.to_string(),
            outcome,
        };
        if let Err(e) = self.store.audit(&ev, self.clock.now()).await {
            tracing::error!(error = %e, "tool audit failed");
        }
    }
}

#[tonic::async_trait]
impl ToolService for Svc {
    async fn propose(
        &self,
        req: Request<ProposeRequest>,
    ) -> Result<Response<ProposeResponse>, Status> {
        // Device targets (ADR-035): owner on the Core host only; the device itself never proposes.
        if !req.get_ref().device_id.is_empty() {
            self.check_peer(&req)?;
            let name = req.get_ref().tool.clone();
            let principal = self
                .authorize_principal(&req, |r| r.principal_id.clone(), &format!("tool.{name}"))
                .await?;
            let args = req
                .get_ref()
                .args
                .iter()
                .map(|a| (a.name.clone(), a.value.clone()))
                .collect();
            let device = req.get_ref().device_id.clone();
            return self
                .0
                .propose_device(&principal, &device, &name, args)
                .await
                .map(Response::new);
        }
        let tool_name = req.get_ref().tool.clone();
        let m = tool::manifest(&tool_name).ok_or_else(|| bad(&ToolError::UnknownTool))?;
        let principal = self
            .authorize_principal(
                &req,
                |r| r.principal_id.clone(),
                &format!("tool.{}", m.name),
            )
            .await?;
        let args: Vec<(String, String)> = req
            .get_ref()
            .args
            .iter()
            .map(|a| (a.name.clone(), a.value.clone()))
            .collect();
        self.0
            .propose_tool(&principal, m, args)
            .await
            .map(Response::new)
    }

    async fn approve(
        &self,
        req: Request<ApproveRequest>,
    ) -> Result<Response<ApproveResponse>, Status> {
        // Only the local owner approves; a remote device can neither grant nor forward an approval.
        self.check_peer(&req)?;
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "tool.approve")
            .await?;
        let run = Uuid::parse_str(&req.get_ref().run_id)
            .map_err(|_| Status::invalid_argument("run_id"))?;
        let d = &self.0;
        let (tool_name, args) = {
            let p = d
                .proposals
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let pr = p
                .get(&run)
                .filter(|p| p.principal == principal && p.created.elapsed() < PROPOSAL_TTL)
                .ok_or_else(|| Status::not_found("proposal expired or unknown: propose again"))?;
            (pr.tool.name, pr.args.clone())
        };
        // The same target the run was recorded with: a pathless tool (a calendar event) is bound to "-".
        let rel = if tool::manifest(tool_name).is_some_and(|m| !tool::takes_path(m)) {
            "-".to_owned()
        } else {
            arg(&args, "path").to_owned()
        };
        let ttl = time::Duration::minutes(10);
        let now = d.clock.now();
        let token = d
            .store
            .grant_approval(
                &principal,
                &format!("tool.{tool_name}"),
                &rel,
                &tool::canonical_args(&args),
                ttl,
                now,
            )
            .await
            .map_err(|_| Status::unavailable("approval store unavailable"))?;
        d.run_audit(&principal, run, "approved").await;
        Ok(Response::new(ApproveResponse {
            approval_id: token.approval_id.to_string(),
            nonce: token.nonce,
            expires_at: Some(prost_types::Timestamp {
                seconds: (now + ttl).unix_timestamp(),
                nanos: 0,
            }),
        }))
    }

    async fn execute(
        &self,
        req: Request<ExecuteRequest>,
    ) -> Result<Response<ExecuteResponse>, Status> {
        let r = req.get_ref().clone();
        let run = Uuid::parse_str(&r.run_id).map_err(|_| Status::invalid_argument("run_id"))?;
        let d = &self.0;
        let row = d
            .store
            .get_tool_run(run)
            .await
            .map_err(|_| Status::unavailable("run store unavailable"))?
            .ok_or_else(|| Status::not_found("unknown run"))?;
        if row.tool.starts_with("device.") {
            self.check_peer(&req)?;
            let principal = self
                .authorize_principal(
                    &req,
                    |x| x.principal_id.clone(),
                    &format!("tool.{}", row.tool),
                )
                .await?;
            if row.principal_id != principal {
                return Err(Status::permission_denied(
                    "the run belongs to another principal",
                ));
            }
            return d
                .dispatch_device(&principal, run, &row.state)
                .await
                .map(Response::new);
        }
        let m = tool::manifest(&row.tool).ok_or_else(|| bad(&ToolError::UnknownTool))?;
        let principal = self
            .authorize_principal(
                &req,
                |x| x.principal_id.clone(),
                &format!("tool.{}", m.name),
            )
            .await?;
        if row.principal_id != principal {
            return Err(Status::permission_denied(
                "the run belongs to another principal",
            ));
        }
        let token = (!r.approval_id.is_empty()).then(|| (r.approval_id.clone(), r.nonce.clone()));
        d.run_tool(&principal, run, row, m, token)
            .await
            .map(Response::new)
    }

    async fn cancel(
        &self,
        req: Request<CancelRunRequest>,
    ) -> Result<Response<CancelRunResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "tool.cancel")
            .await?;
        let run = Uuid::parse_str(&req.get_ref().run_id)
            .map_err(|_| Status::invalid_argument("run_id"))?;
        let d = &self.0;
        let row = d
            .store
            .get_tool_run(run)
            .await
            .map_err(|_| Status::unavailable("run store unavailable"))?
            .ok_or_else(|| Status::not_found("unknown run"))?;
        if row.principal_id != principal {
            return Err(Status::permission_denied(
                "the run belongs to another principal",
            ));
        }
        // Only a run that has not started can be cancelled; a running effect is never abandoned mid-way.
        d.store
            .transition_tool_run(
                run,
                &row.state,
                "CANCELLED",
                None,
                Some("cancelled by owner"),
                d.clock.now(),
            )
            .await
            .map_err(|_| Status::failed_precondition("the run can no longer be cancelled"))?;
        d.proposals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&run);
        d.device_tasks.forget(run);
        d.run_audit(&principal, run, "CANCELLED").await;
        Ok(Response::new(CancelRunResponse {
            state: "CANCELLED".into(),
        }))
    }

    async fn list_runs(
        &self,
        req: Request<ListRunsRequest>,
    ) -> Result<Response<ListRunsResponse>, Status> {
        let principal = self
            .authorize_principal(&req, |r| r.principal_id.clone(), "tool.runs.read")
            .await?;
        let runs = self
            .0
            .store
            .list_tool_runs(&principal, i64::from(req.get_ref().limit.max(1)))
            .await
            .map_err(|_| Status::unavailable("run store unavailable"))?;
        Ok(Response::new(ListRunsResponse {
            runs: runs
                .into_iter()
                .map(|r| RunInfo {
                    run_id: r.run_id.to_string(),
                    tool: r.tool,
                    target: r.target,
                    state: r.state,
                    detail: r.detail.unwrap_or_default(),
                })
                .collect(),
        }))
    }
}

impl Daemon {
    /// Validates, dry-runs and records one tool use. Policy for `tool.<name>` must already hold.
    pub(crate) async fn propose_tool(
        &self,
        principal: &str,
        m: &'static ToolManifest,
        args: Vec<(String, String)>,
    ) -> Result<ProposeResponse, Status> {
        let principal = principal.to_owned();
        let d = self;
        tool::validate(m, &args).map_err(|e| bad(&e))?;
        let root = d
            .workspace
            .get()
            .ok_or_else(|| Status::failed_precondition("no workspace is configured"))?;
        let pathless = !tool::takes_path(m);
        let rel = if pathless {
            "-".to_owned()
        } else {
            arg(&args, "path").to_owned()
        };
        let rel = rel.as_str();
        let target = if pathless {
            root.to_path_buf()
        } else {
            resolve_for(root, rel, m)?
        };

        let (mut diff, mut expect) = (String::new(), None);
        if m.side_effect == SideEffect::WorkspaceWrite && m.name != "fs.write" {
            diff = fs_preview(root, m, &args, &target)?;
        }
        if m.name == "fs.write" {
            let content = arg(&args, "content");
            let expected = arg(&args, "expected");
            let now_hash = current_hash(&target)?;
            match (expected, &now_hash) {
                ("absent", None) => {}
                (e, Some(h)) if e == h => {}
                _ => {
                    return Err(Status::failed_precondition(
                        "the file is not in the state the author saw",
                    ));
                }
            }
            let old = if now_hash.is_some() {
                String::from_utf8_lossy(
                    &read_bounded(&target, MAX_FILE_BYTES)
                        .map_err(|_| Status::failed_precondition("target cannot be read"))?
                        .0,
                )
                .into_owned()
            } else {
                String::new()
            };
            diff = tool::cap(&tool::line_diff(&old, content), 64 * 1024).0;
            expect = Some(tool::sha256_hex(content.as_bytes()));
        }
        if m.name.starts_with("github.") && !crate::github::args_valid(d, m.name, &args) {
            return Err(Status::invalid_argument(
                "GitHub is not connected, or the repository is not one of yours, or a field is not valid",
            ));
        }
        if m.side_effect == SideEffect::External {
            diff = external_preview(m, &args)?;
        }
        let needs_approval = m.risk > Risk::Low;
        let digest = action_digest(
            &format!("tool.{}", m.name),
            rel,
            &tool::canonical_args(&args),
        );
        let state = if needs_approval {
            "WAITING_APPROVAL"
        } else {
            "READY"
        };
        let risk = match m.risk {
            Risk::Low => "low",
            Risk::Medium => "medium",
            Risk::High => "high",
        };
        let run = d
            .store
            .create_tool_run(
                &NewRun {
                    principal: &principal,
                    tool: m.name,
                    target: rel,
                    params_digest: digest,
                    risk,
                    expect_sha256: expect.as_deref(),
                    state,
                },
                d.clock.now(),
            )
            .await
            .map_err(|_| Status::unavailable("run store unavailable"))?;
        {
            let mut p = d
                .proposals
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            p.retain(|_, v| v.created.elapsed() < PROPOSAL_TTL);
            p.insert(
                run,
                Proposal {
                    principal: principal.clone(),
                    tool: m,
                    args,
                    created: Instant::now(),
                },
            );
        }
        d.run_audit(&principal, run, state).await;
        diff.shrink_to_fit();
        Ok(ProposeResponse {
            run_id: run.to_string(),
            tool: m.name.into(),
            target: rel.into(),
            risk: risk.into(),
            requires_approval: needs_approval,
            state: state.into(),
            diff,
            params_digest: hex(&digest),
        })
    }
}

impl Daemon {
    /// Runs a proposed tool use: approval (when required), journal, effect, verification.
    pub(crate) async fn run_tool(
        &self,
        principal: &str,
        run: Uuid,
        row: jarvis_store::RunRow,
        m: &'static ToolManifest,
        approval: Option<(String, String)>,
    ) -> Result<ExecuteResponse, Status> {
        let principal = principal.to_owned();
        let d = self;
        let (approval_id, nonce) = approval.unwrap_or_default();
        let args = {
            let p = d
                .proposals
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            p.get(&run)
                .filter(|p| p.principal == principal && p.created.elapsed() < PROPOSAL_TTL)
                .map(|p| p.args.clone())
        }
        .ok_or_else(|| Status::not_found("proposal expired or unknown: propose again"))?;
        let root = d
            .workspace
            .get()
            .ok_or_else(|| Status::failed_precondition("no workspace is configured"))?
            .clone();
        let now = d.clock.now();

        // Approval: consumed exactly once, in the transaction that re-evaluates policy.
        if row.state == "WAITING_APPROVAL" {
            let id = Uuid::parse_str(&approval_id)
                .map_err(|_| Status::permission_denied("approval is not valid for this action"))?;
            let token = jarvis_store::ApprovalToken {
                approval_id: id,
                nonce,
            };
            d.store
                .consume_approval(
                    &token,
                    &principal,
                    &format!("tool.{}", m.name),
                    &row.target,
                    &tool::canonical_args(&args),
                    now,
                )
                .await
                .map_err(|_| Status::permission_denied("approval is not valid for this action"))?;
            d.store
                .transition_tool_run(run, "WAITING_APPROVAL", "READY", None, None, now)
                .await
                .map_err(|_| Status::aborted("the run changed state"))?;
        } else if row.state != "READY" {
            return Err(Status::failed_precondition("the run is not ready"));
        }
        // Journal intent before touching anything (REQ-EXE-003).
        d.store
            .transition_tool_run(run, "READY", "RUNNING", None, None, d.clock.now())
            .await
            .map_err(|_| Status::aborted("the run changed state"))?;
        d.inc("tool.runs");

        // The capability token (REQ-TOOL-002): minted here only after authentication, validation,
        // policy and the bound approval; the adapter verifies it again and never trusts the caller.
        let args_sha = tool::sha256_hex(&tool::canonical_args(&args));
        let bind = crate::tool_cap::Binding {
            principal: &principal,
            run,
            tool: m.name,
            target: &row.target,
            args_sha256: &args_sha,
        };
        let token = d.tool_caps.issue(&bind, now.unix_timestamp());
        let outcome = if m.side_effect == SideEffect::External {
            let at = d.clock.now().unix_timestamp();
            let grant = d.tool_caps.verify(token.as_deref(), &bind, at);
            let call = async {
                grant.map_err(|_| Failure::Failed("capability_denied"))?;
                let done = if m.name.starts_with("github.") {
                    d.github_write(m.name, &args).await
                } else if m.name == "calendar.event.delete" || m.name == "calendar.event.update" {
                    d.change_calendar_event(&principal, m.name, &args).await
                } else if m.name == "gmail.draft.reply" {
                    d.create_gmail_reply(&principal, &args).await
                } else if m.name == "gmail.draft.create" {
                    d.create_gmail_draft(&principal, &args).await
                } else {
                    d.create_calendar_event(&principal, run, &args).await
                };
                done.map(|output| Done {
                    output,
                    truncated: false,
                    observed: None,
                })
                .map_err(|(unknown, why)| {
                    if unknown {
                        Failure::Unknown(why)
                    } else {
                        Failure::Failed(why)
                    }
                })
            };
            match tokio::time::timeout(Duration::from_millis(m.timeout_ms), call).await {
                Ok(o) => o,
                Err(_) => Err(Failure::Unknown("timed out; effect not confirmed")),
            }
        } else if m.side_effect == SideEffect::NetworkRead {
            let at = d.clock.now().unix_timestamp();
            let grant = d.tool_caps.verify(token.as_deref(), &bind, at);
            let call = async {
                grant.map_err(|_| Failure::Failed("capability_denied"))?;
                let result = if m.name.starts_with("github.") {
                    d.github_read(m.name, &args).await
                } else if m.name == "wiki.search" {
                    d.wiki_now(arg(&args, "query")).await
                } else if m.name == "web.search" {
                    d.web_search_now(arg(&args, "query")).await
                } else if m.name == "news.headlines" {
                    d.news_now().await
                } else {
                    d.weather_now(arg(&args, "place")).await
                };
                result
                    .map(|output| Done {
                        output,
                        truncated: false,
                        observed: None,
                    })
                    .map_err(Failure::Failed)
            };
            match tokio::time::timeout(Duration::from_millis(m.timeout_ms), call).await {
                Ok(o) => o,
                Err(_) => Err(Failure::Failed("timed out")),
            }
        } else {
            let work = {
                let (args, m, caps) = (args.clone(), m, Arc::clone(&d.tool_caps));
                let (principal, target, args_sha) =
                    (principal.clone(), row.target.clone(), args_sha.clone());
                let at = d.clock.now().unix_timestamp();
                tokio::task::spawn_blocking(move || {
                    let bind = crate::tool_cap::Binding {
                        principal: &principal,
                        run,
                        tool: m.name,
                        target: &target,
                        args_sha256: &args_sha,
                    };
                    guarded_perform(&caps, token.as_deref(), &bind, at, &root, m, &args)
                })
            };
            match tokio::time::timeout(Duration::from_millis(m.timeout_ms), work).await {
                Ok(Ok(o)) => o,
                Ok(Err(_)) => Err(Failure::Failed("worker panicked")),
                Err(_) => Err(Failure::Unknown("timed out; effect not confirmed")),
            }
        };
        let out = match outcome {
            Ok(done) => {
                let (state, ok) = if let Some(want) = &row.expect_sha256 {
                    d.store
                        .transition_tool_run(run, "RUNNING", "VERIFYING", None, None, d.clock.now())
                        .await
                        .map_err(|_| Status::aborted("the run changed state"))?;
                    if done.observed.as_deref() == Some(want.as_str()) {
                        ("SUCCEEDED", true)
                    } else {
                        ("FAILED", false)
                    }
                } else {
                    ("SUCCEEDED", true)
                };
                let from = if row.expect_sha256.is_some() {
                    "VERIFYING"
                } else {
                    "RUNNING"
                };
                let detail = if ok {
                    None
                } else {
                    Some("postcondition_failed")
                };
                d.store
                    .transition_tool_run(
                        run,
                        from,
                        state,
                        done.observed.as_deref().filter(|_| ok),
                        detail,
                        d.clock.now(),
                    )
                    .await
                    .map_err(|_| Status::aborted("the run changed state"))?;
                let (text, redacted) = tool::redact(&done.output);
                let (text, truncated) = tool::cap(&text, m.max_output_bytes);
                ExecuteResponse {
                    run_id: run.to_string(),
                    state: state.into(),
                    output: text,
                    output_truncated: truncated || done.truncated,
                    output_redacted: redacted,
                    postcondition_checked: row.expect_sha256.is_some(),
                    postcondition_ok: ok,
                    result_sha256: if ok {
                        done.observed.unwrap_or_default()
                    } else {
                        String::new()
                    },
                    detail: detail.unwrap_or_default().into(),
                }
            }
            Err(f) => {
                let (to, why) = match f {
                    Failure::Failed(w) => ("FAILED", w),
                    Failure::Unknown(w) => ("UNKNOWN_EFFECT", w),
                };
                d.store
                    .transition_tool_run(run, "RUNNING", to, None, Some(why), d.clock.now())
                    .await
                    .map_err(|_| Status::aborted("the run changed state"))?;
                ExecuteResponse {
                    run_id: run.to_string(),
                    state: to.into(),
                    detail: why.into(),
                    ..Default::default()
                }
            }
        };
        d.proposals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&run);
        d.run_audit(&principal, run, &out.state).await;
        Ok(out)
    }
}

/// What the confirmation window shows for a tool that acts outside the workspace: every field the owner is approving, and
/// nothing the model could add later (the approval is bound to these exact arguments). Also checks what the schema cannot.
fn external_preview(m: &ToolManifest, args: &[(String, String)]) -> Result<String, Status> {
    use time::OffsetDateTime;
    use time::format_description::well_known::Rfc3339;
    if m.name == "gmail.draft.create" {
        if jarvis_domain::mail::draft_raw(arg(args, "to"), arg(args, "subject"), arg(args, "body"))
            .is_none()
        {
            return Err(Status::invalid_argument(
                "the draft needs one plain address, a one-line subject and a text",
            ));
        }
        return Ok(format!(
            "Nuova bozza in Gmail (non viene inviata)\nA: {}\nOggetto: {}\nTesto:\n{}\n",
            arg(args, "to").trim(),
            arg(args, "subject").trim(),
            arg(args, "body")
        ));
    }
    if m.name == "gmail.draft.reply" {
        if !jarvis_domain::mail::valid_search_subject(arg(args, "subject"))
            || arg(args, "body").trim().is_empty()
        {
            return Err(Status::invalid_argument(
                "the reply needs the exact subject of the conversation (one line, no quotes) and a text",
            ));
        }
        return Ok(format!(
            "Bozza di risposta in Gmail (non viene inviata)\nConversazione: ultimo messaggio con oggetto \"{}\"\nDestinatario: il mittente di quel messaggio\nTesto:\n{}\n",
            arg(args, "subject").trim(),
            arg(args, "body")
        ));
    }
    if m.name.starts_with("github.") {
        return jarvis_domain::github::preview(m.name, &|n| arg(args, n).to_owned())
            .ok_or_else(|| Status::invalid_argument("the GitHub fields are not valid"));
    }
    if m.name == "calendar.event.delete" || m.name == "calendar.event.update" {
        let when = |n: &str| {
            OffsetDateTime::parse(arg(args, n), &Rfc3339)
                .map_err(|_| Status::invalid_argument("dates must be RFC 3339 date-times"))
        };
        if arg(args, "summary").trim().is_empty() {
            return Err(Status::invalid_argument(
                "name the event by its exact title",
            ));
        }
        when("start")?;
        if m.name == "calendar.event.delete" {
            return Ok(format!(
                "ELIMINA dal calendario principale l'evento\nTitolo: {}\nInizio: {}\n(deve esserci un solo evento con questi dati)\n",
                arg(args, "summary"),
                arg(args, "start")
            ));
        }
        let (ns, nst, ne) = (
            arg(args, "new_summary"),
            arg(args, "new_start"),
            arg(args, "new_end"),
        );
        if ns.is_empty() && nst.is_empty() && ne.is_empty() {
            return Err(Status::invalid_argument("say what to change"));
        }
        if nst.is_empty() != ne.is_empty() {
            return Err(Status::invalid_argument(
                "a new start needs a new end, and the other way round",
            ));
        }
        let mut out = format!(
            "Modifica l'evento\nTitolo: {}\nInizio: {}\n",
            arg(args, "summary"),
            arg(args, "start")
        );
        if !ns.is_empty() {
            out.push_str(&format!("Nuovo titolo: {ns}\n"));
        }
        if !nst.is_empty() {
            let (a, b) = (when("new_start")?, when("new_end")?);
            if b <= a {
                return Err(Status::invalid_argument(
                    "the event must end after it starts",
                ));
            }
            out.push_str(&format!("Nuovo inizio: {nst}\nNuova fine: {ne}\n"));
        }
        return Ok(out);
    }
    if m.name != "calendar.event.create" {
        return Err(Status::invalid_argument("unknown external tool"));
    }
    if arg(args, "summary").trim().is_empty() {
        return Err(Status::invalid_argument("the event needs a title"));
    }
    let when = |n: &str| {
        OffsetDateTime::parse(arg(args, n), &Rfc3339)
            .map_err(|_| Status::invalid_argument("start and end must be RFC 3339 date-times"))
    };
    let (start, end) = (when("start")?, when("end")?);
    if end <= start {
        return Err(Status::invalid_argument(
            "the event must end after it starts",
        ));
    }
    let mut out = format!(
        "Nuovo evento nel calendario principale\nTitolo: {}\nInizio: {}\nFine: {}\n",
        arg(args, "summary"),
        arg(args, "start"),
        arg(args, "end"),
    );
    if !arg(args, "description").is_empty() {
        out.push_str(&format!("Descrizione: {}\n", arg(args, "description")));
    }
    Ok(out)
}

/// Bounds of the read-only walkers: they can never exhaust the Core, whatever the workspace holds.
const WALK_MAX_ENTRIES: usize = 2_000;
const WALK_MAX_DEPTH: usize = 6;
const WALK_MAX_LINES: usize = 300;
const SEARCH_MAX_FILE_BYTES: u64 = 1024 * 1024;

/// Lists entries below `root` (relative, `/`-suffixed directories). With a lower-cased `query` it instead returns
/// the names and the text lines (`path:line: text`) that contain it. Symbolic links are never followed.
/// The flag says a bound was hit.
fn walk(root: &Path, query: Option<&str>) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let mut seen = 0usize;
    let mut cut = false;
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.filter_map(Result::ok) {
            seen += 1;
            if seen > WALK_MAX_ENTRIES || out.len() >= WALK_MAX_LINES {
                return (out, true);
            }
            let path = e.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            let is_dir = meta.is_dir();
            match query {
                None => out.push(format!("{rel}{}", if is_dir { "/" } else { "" })),
                Some(q) => {
                    if rel.to_lowercase().contains(q) {
                        out.push(format!("{rel}{}", if is_dir { "/" } else { "" }));
                    }
                    if meta.is_file()
                        && meta.len() <= SEARCH_MAX_FILE_BYTES
                        && let Ok(text) = std::fs::read_to_string(&path)
                    {
                        for (i, l) in text.lines().enumerate() {
                            if l.to_lowercase().contains(q) {
                                out.push(format!("{rel}:{}: {}", i + 1, l.trim()));
                                if out.len() >= WALK_MAX_LINES {
                                    return (out, true);
                                }
                            }
                        }
                    }
                }
            }
            if is_dir {
                if depth + 1 < WALK_MAX_DEPTH {
                    stack.push((path, depth + 1));
                } else {
                    cut = true;
                }
            }
        }
    }
    (out, cut)
}

enum Failure {
    Failed(&'static str),
    Unknown(&'static str),
}

struct Done {
    output: String,
    truncated: bool,
    observed: Option<String>,
}

/// The only way to reach an adapter: without a valid, unspent token bound to this exact call the
/// adapter does not run, and no model output can change that.
fn guarded_perform(
    caps: &crate::tool_cap::ToolCaps,
    token: Option<&str>,
    bind: &crate::tool_cap::Binding<'_>,
    now: i64,
    root: &Path,
    m: &'static ToolManifest,
    args: &[(String, String)],
) -> Result<Done, Failure> {
    let grant = caps
        .verify(token, bind, now)
        .map_err(|_| Failure::Failed("capability_denied"))?;
    perform(&grant, root, m, args, bind.run)
}

/// Tools that touch nothing outside themselves: the machine's clock and arithmetic. Same input, same answer.
fn perform_pathless(m: &'static ToolManifest, args: &[(String, String)]) -> Result<Done, Failure> {
    let output = match m.name {
        "time.now" => crate::conversation::local_time_text(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .and_then(|d| i64::try_from(d.as_secs()).ok())
                .unwrap_or(0),
        ),
        "calc.eval" => {
            let e = arg(args, "expression");
            jarvis_domain::reason::evaluate(e)
                .map(|v| format!("{e} = {}", jarvis_domain::reason::format_number(v)))
                .map_err(|_| Failure::Failed("the expression cannot be evaluated"))?
        }
        _ => return Err(Failure::Failed("unknown tool")),
    };
    Ok(Done {
        output,
        truncated: false,
        observed: None,
    })
}

fn perform(
    _grant: &crate::tool_cap::Grant,
    root: &Path,
    m: &'static ToolManifest,
    args: &[(String, String)],
    run: Uuid,
) -> Result<Done, Failure> {
    if !tool::takes_path(m) {
        return perform_pathless(m, args);
    }
    let target = resolve_for(root, arg(args, "path"), m)
        .map_err(|_| Failure::Failed("path no longer resolves inside the workspace"))?;
    match m.name {
        "fs.list" => {
            let mut names: Vec<String> = std::fs::read_dir(&target)
                .map_err(|_| Failure::Failed("not a readable directory"))?
                .filter_map(Result::ok)
                .map(|e| {
                    format!(
                        "{}{}",
                        e.file_name().to_string_lossy(),
                        if e.path().is_dir() { "/" } else { "" }
                    )
                })
                .collect();
            names.sort();
            Ok(Done {
                output: names.join("\n"),
                truncated: false,
                observed: None,
            })
        }
        "fs.stat" => {
            let meta =
                std::fs::symlink_metadata(&target).map_err(|_| Failure::Failed("not found"))?;
            let kind = if meta.is_dir() { "directory" } else { "file" };
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            let mut out = format!(
                "type: {kind}\nsize: {}\nmodified_unix: {modified}",
                meta.len()
            );
            if meta.is_file()
                && let Ok(Some(h)) = current_hash(&target)
            {
                out.push_str(&format!("\nsha256: {h}"));
            }
            Ok(Done {
                output: out,
                truncated: false,
                observed: None,
            })
        }
        "fs.tree" => {
            let (mut lines, cut) = walk(&target, None);
            lines.sort();
            let (text, capped) = tool::cap(&lines.join("\n"), m.max_output_bytes);
            Ok(Done {
                output: text,
                truncated: cut || capped,
                observed: None,
            })
        }
        "fs.search" => {
            let q = arg(args, "query").to_lowercase();
            if q.trim().is_empty() {
                return Err(Failure::Failed("empty query"));
            }
            let (mut lines, cut) = walk(&target, Some(&q));
            lines.sort();
            let (text, capped) = tool::cap(&lines.join("\n"), m.max_output_bytes);
            Ok(Done {
                output: text,
                truncated: cut || capped,
                observed: None,
            })
        }
        "fs.read" => {
            let limit = u64::try_from(m.max_output_bytes).unwrap_or(u64::MAX);
            let (bytes, more) =
                read_bounded(&target, limit).map_err(|_| Failure::Failed("not a readable file"))?;
            let (text, cut) = tool::cap(&String::from_utf8_lossy(&bytes), m.max_output_bytes);
            Ok(Done {
                output: text,
                truncated: more || cut,
                observed: None,
            })
        }
        "fs.write" => {
            let content = arg(args, "content");
            let expected = arg(args, "expected");
            // Re-check the precondition at the moment of the effect, not only at proposal time.
            match (
                expected,
                current_hash(&target).map_err(|_| Failure::Failed("target cannot be read"))?,
            ) {
                ("absent", None) => {}
                (e, Some(h)) if e == h => {}
                _ => {
                    return Err(Failure::Failed(
                        "precondition_failed: the file changed since the proposal",
                    ));
                }
            }
            let dir = target.parent().ok_or(Failure::Failed("no parent"))?;
            let tmp = dir.join(format!(".jarvis-tmp-{run}"));
            let write = || -> std::io::Result<()> {
                use std::io::Write;
                let mut f = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&tmp)?;
                f.write_all(content.as_bytes())?;
                f.sync_all()?;
                std::fs::rename(&tmp, &target)?;
                std::fs::File::open(dir).and_then(|d| d.sync_all())
            };
            if write().is_err() {
                let _ = std::fs::remove_file(&tmp);
                return Err(Failure::Unknown(
                    "write did not complete; the file system was not observed afterwards",
                ));
            }
            // Postcondition input: what is really on disk now, read back independently of what we wrote.
            let observed =
                current_hash(&target).map_err(|_| Failure::Unknown("written but not readable"))?;
            Ok(Done {
                output: format!("wrote {} bytes to {}", content.len(), arg(args, "path")),
                truncated: false,
                observed,
            })
        }
        "fs.mkdir" => {
            if is_trash(root, &target) {
                return Err(Failure::Failed("the trash folder is managed by JARVIS"));
            }
            std::fs::create_dir_all(&target)
                .map_err(|_| Failure::Unknown("the folder was not confirmed"))?;
            if !target.is_dir() {
                return Err(Failure::Unknown("the folder was not confirmed"));
            }
            Ok(Done {
                output: format!("Cartella creata: {}", arg(args, "path")),
                truncated: false,
                observed: None,
            })
        }
        "fs.move" => {
            let to = resolve(root, arg(args, "to")).map_err(|_| {
                Failure::Failed("destination does not resolve inside the workspace")
            })?;
            if is_trash(root, &target) || is_trash(root, &to) || to.starts_with(&target) {
                return Err(Failure::Failed("path not allowed"));
            }
            if std::fs::symlink_metadata(&target).is_err() {
                return Err(Failure::Failed("nothing at the source path"));
            }
            if std::fs::symlink_metadata(&to).is_ok() {
                return Err(Failure::Failed("the destination already exists"));
            }
            std::fs::rename(&target, &to)
                .map_err(|_| Failure::Unknown("the move was not confirmed"))?;
            if std::fs::symlink_metadata(&to).is_err() || std::fs::symlink_metadata(&target).is_ok()
            {
                return Err(Failure::Unknown("the move was not confirmed"));
            }
            Ok(Done {
                output: format!("Spostato: {} -> {}", arg(args, "path"), arg(args, "to")),
                truncated: false,
                observed: None,
            })
        }
        "fs.delete" => {
            if is_trash(root, &target) {
                return Err(Failure::Failed("the trash folder is managed by JARVIS"));
            }
            if std::fs::symlink_metadata(&target).is_err() {
                return Err(Failure::Failed("nothing at that path"));
            }
            let bin = root.join(TRASH);
            std::fs::create_dir_all(&bin)
                .map_err(|_| Failure::Failed("the trash cannot be created"))?;
            let name = target
                .file_name()
                .ok_or(Failure::Failed("no name"))?
                .to_string_lossy()
                .into_owned();
            let kept = bin.join(format!("{run}-{name}"));
            std::fs::rename(&target, &kept)
                .map_err(|_| Failure::Unknown("the removal was not confirmed"))?;
            if std::fs::symlink_metadata(&target).is_ok()
                || std::fs::symlink_metadata(&kept).is_err()
            {
                return Err(Failure::Unknown("the removal was not confirmed"));
            }
            Ok(Done {
                output: format!(
                    "Eliminato: {} (nel cestino: {TRASH}/{run}-{name})",
                    arg(args, "path")
                ),
                truncated: false,
                observed: None,
            })
        }
        _ => Err(Failure::Failed("tool has no adapter")),
    }
}

/// Keeps the module's `Arc` import honest for the daemon handle used in tests.
#[allow(dead_code)]
type _D = Arc<Daemon>;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod capability_tests {
    use super::*;
    use crate::tool_cap::{Binding, ToolCaps};

    fn write_args(path: &str, content: &str) -> Vec<(String, String)> {
        vec![
            ("path".into(), path.into()),
            ("content".into(), content.into()),
            ("expected".into(), "absent".into()),
        ]
    }

    fn bind<'a>(run: Uuid, args: &'a str, path: &'a str) -> Binding<'a> {
        Binding {
            principal: "owner",
            run,
            tool: "fs.write",
            target: path,
            args_sha256: args,
        }
    }

    #[test]
    fn the_adapter_does_nothing_without_a_valid_token_whatever_the_caller_claims() {
        let dir = std::env::temp_dir().join(format!("jarvis-cap-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let m = tool::manifest("fs.write").unwrap();
        let args = write_args("a.txt", "hello");
        let sha = tool::sha256_hex(&tool::canonical_args(&args));
        let caps = ToolCaps::default();
        let run = Uuid::new_v4();
        let b = bind(run, &sha, "a.txt");

        // No token, junk token, a token for other arguments: refused, and the file does not appear.
        let other = tool::sha256_hex(&tool::canonical_args(&write_args("a.txt", "EVIL")));
        let wrong = caps.issue(&bind(run, &other, "a.txt"), 100).unwrap();
        for t in [None, Some("junk"), Some(wrong.as_str())] {
            let r = guarded_perform(&caps, t, &b, 101, &dir, m, &args);
            assert!(matches!(r, Err(Failure::Failed("capability_denied"))));
            assert!(!dir.join("a.txt").exists());
        }
        // The right token works once.
        let t = caps.issue(&b, 100).unwrap();
        assert!(guarded_perform(&caps, Some(&t), &b, 101, &dir, m, &args).is_ok());
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "hello");
        // Replaying it, or presenting it after it expired, does nothing.
        std::fs::remove_file(dir.join("a.txt")).unwrap();
        let again = guarded_perform(&caps, Some(&t), &b, 101, &dir, m, &args);
        assert!(matches!(again, Err(Failure::Failed("capability_denied"))));
        let t2 = caps.issue(&b, 100).unwrap();
        let late = guarded_perform(
            &caps,
            Some(&t2),
            &b,
            100 + crate::tool_cap::TTL_SECS,
            &dir,
            m,
            &args,
        );
        assert!(matches!(late, Err(Failure::Failed("capability_denied"))));
        assert!(!dir.join("a.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// Remote view of this service: reads pass to the normal handlers (default-deny policy, the device acts only as itself); every
/// other call is refused before any policy is consulted (ADR-029).
#[derive(Clone)]
pub(crate) struct ReadOnlyTools(pub(crate) Svc);

#[tonic::async_trait]
impl jarvis_contracts::v1::tool_service_server::ToolService for ReadOnlyTools {
    async fn propose(
        &self,
        _: tonic::Request<jarvis_contracts::v1::ProposeRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::ProposeResponse>, tonic::Status> {
        Err(tonic::Status::permission_denied(
            "tools can only be changed on the Core host",
        ))
    }

    async fn approve(
        &self,
        _: tonic::Request<jarvis_contracts::v1::ApproveRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::ApproveResponse>, tonic::Status> {
        Err(tonic::Status::permission_denied(
            "tools can only be changed on the Core host",
        ))
    }

    async fn execute(
        &self,
        _: tonic::Request<jarvis_contracts::v1::ExecuteRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::ExecuteResponse>, tonic::Status> {
        Err(tonic::Status::permission_denied(
            "tools can only be changed on the Core host",
        ))
    }

    async fn cancel(
        &self,
        _: tonic::Request<jarvis_contracts::v1::CancelRunRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::CancelRunResponse>, tonic::Status> {
        Err(tonic::Status::permission_denied(
            "tools can only be changed on the Core host",
        ))
    }

    async fn list_runs(
        &self,
        req: tonic::Request<jarvis_contracts::v1::ListRunsRequest>,
    ) -> Result<tonic::Response<jarvis_contracts::v1::ListRunsResponse>, tonic::Status> {
        <Svc as jarvis_contracts::v1::tool_service_server::ToolService>::list_runs(&self.0, req)
            .await
    }
}
