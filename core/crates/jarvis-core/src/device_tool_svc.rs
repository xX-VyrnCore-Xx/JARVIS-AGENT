//! Device tools (ADR-035, ADR-029 strict carve-out): the Core host owner proposes and dispatches; a paired
//! device can only `Claim` tasks the Core created for that device and `Report` their result.
//!
//! A device never proposes, approves, executes or cancels. The token that lets it report is minted when the
//! device claims a task, is bound to run, adapter, device and arguments, lives seconds and is spent once.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use jarvis_contracts::v1::{
    ClaimDeviceTaskRequest, ClaimDeviceTaskResponse, DeviceTask, ExecuteResponse, ProposeResponse,
    ReportDeviceTaskRequest, ReportDeviceTaskResponse, ToolArg,
    device_tool_service_server::DeviceToolService,
};
use jarvis_domain::device_tool::{self, DeviceToolManifest};
use jarvis_domain::tool;
use jarvis_store::{NewRun, action_digest};
use tonic::{Request, Response, Status};
use uuid::Uuid;

use crate::Daemon;
use crate::service::{Caller, Svc};
use crate::tool_cap::Binding;

/// A task nobody dispatched is dropped after this.
const PROPOSAL_TTL: Duration = Duration::from_secs(15 * 60);
/// A dispatched task the device never claimed fails after this.
const CLAIM_TTL: Duration = Duration::from_secs(120);
/// A claimed task never reported has an unknown effect after this.
const REPORT_TTL: Duration = Duration::from_secs(60);
const MAX_WAIT_SECS: u32 = 30;
const MAX_DETAIL: usize = 512;

type Taken = (
    Uuid,
    String,
    &'static DeviceToolManifest,
    Vec<(String, String)>,
);

struct Pending {
    principal: String,
    device: String,
    tool: &'static DeviceToolManifest,
    args: Vec<(String, String)>,
    created: Instant,
    dispatched: Option<Instant>,
    claimed: Option<Instant>,
}

/// In-memory queue of device tasks (the durable record is the `tool_run` row).
#[derive(Default)]
pub(crate) struct DeviceTasks {
    map: Mutex<HashMap<Uuid, Pending>>,
    wake: tokio::sync::Notify,
}

impl DeviceTasks {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Pending>> {
        self.map
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn forget(&self, run: Uuid) {
        self.lock().remove(&run);
    }
}

fn fingerprint(device_id: &str) -> Option<[u8; 32]> {
    if device_id.len() != 64
        || !device_id
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&device_id[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

fn describe(name: &str, args: &[(String, String)]) -> String {
    let a = args
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(", ");
    if a.is_empty() {
        name.to_owned()
    } else {
        format!("{name} ({a})")
    }
}

impl Daemon {
    /// Drops stale tasks and settles the runs whose device went silent.
    async fn sweep_device_tasks(&self) {
        let now = Instant::now();
        let mut expired = Vec::new();
        {
            let mut m = self.device_tasks.lock();
            m.retain(|run, p| {
                let (stale, to, why) = match (p.dispatched, p.claimed) {
                    (None, _) => (p.created.elapsed() >= PROPOSAL_TTL, "", ""),
                    (Some(d), None) => (
                        now.duration_since(d) >= CLAIM_TTL,
                        "FAILED",
                        "the device did not claim the task in time",
                    ),
                    (Some(_), Some(c)) => (
                        now.duration_since(c) >= REPORT_TTL,
                        "UNKNOWN_EFFECT",
                        "the device did not report a result",
                    ),
                };
                if stale && !to.is_empty() {
                    expired.push((*run, to, why));
                }
                !stale
            });
        }
        for (run, to, why) in expired {
            let _ = self
                .store
                .transition_tool_run(run, "RUNNING", to, None, Some(why), self.clock.now())
                .await;
            self.run_audit("core", run, to).await;
        }
    }

    /// Propose a tool for a paired device. Low risk runs without a modal; always journaled.
    pub(crate) async fn propose_device(
        &self,
        principal: &str,
        device_id: &str,
        name: &str,
        args: Vec<(String, String)>,
    ) -> Result<ProposeResponse, Status> {
        let m = device_tool::validate(name, &args)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let fp = fingerprint(device_id)
            .ok_or_else(|| Status::invalid_argument("device_id must be a device fingerprint"))?;
        let owner = self
            .store
            .device_principal(&fp)
            .await
            .map_err(|_| Status::unavailable("device lookup failed"))?;
        if owner.as_deref() != Some(principal) {
            return Err(Status::failed_precondition(
                "the device is not paired for this principal",
            ));
        }
        let risk = device_tool::assess(m.name, Some(m.risk));
        if risk > jarvis_domain::tool::Risk::Low {
            return Err(Status::failed_precondition(
                "device tools above low risk need the approval flow, which is not available yet",
            ));
        }
        let digest = action_digest(
            &format!("tool.{}", m.name),
            device_id,
            &tool::canonical_args(&args),
        );
        let run = self
            .store
            .create_tool_run(
                &NewRun {
                    principal,
                    tool: m.name,
                    target: device_id,
                    params_digest: digest,
                    risk: "low",
                    expect_sha256: None,
                    state: "READY",
                },
                self.clock.now(),
            )
            .await
            .map_err(|_| Status::unavailable("run store unavailable"))?;
        let diff = describe(m.name, &args);
        {
            let mut t = self.device_tasks.lock();
            t.insert(
                run,
                Pending {
                    principal: principal.to_owned(),
                    device: device_id.to_owned(),
                    tool: m,
                    args,
                    created: Instant::now(),
                    dispatched: None,
                    claimed: None,
                },
            );
        }
        self.run_audit(principal, run, "READY").await;
        Ok(ProposeResponse {
            run_id: run.to_string(),
            tool: m.name.into(),
            target: device_id.into(),
            risk: "low".into(),
            requires_approval: false,
            state: "READY".into(),
            diff,
            params_digest: hex32(&digest),
        })
    }

    /// Hands a READY device run to the device queue.
    pub(crate) async fn dispatch_device(
        &self,
        principal: &str,
        run: Uuid,
        state: &str,
    ) -> Result<ExecuteResponse, Status> {
        if state != "READY" {
            return Err(Status::failed_precondition("the run is not ready"));
        }
        {
            let t = self.device_tasks.lock();
            let p = t
                .get(&run)
                .filter(|p| p.principal == principal && p.dispatched.is_none())
                .ok_or_else(|| Status::not_found("proposal expired or unknown: propose again"))?;
            if p.created.elapsed() >= PROPOSAL_TTL {
                return Err(Status::not_found("proposal expired: propose again"));
            }
        }
        self.store
            .transition_tool_run(
                run,
                "READY",
                "RUNNING",
                None,
                Some("sent to the device"),
                self.clock.now(),
            )
            .await
            .map_err(|_| Status::failed_precondition("the run can no longer be dispatched"))?;
        if let Some(p) = self.device_tasks.lock().get_mut(&run) {
            p.dispatched = Some(Instant::now());
        }
        self.device_tasks.wake.notify_waiters();
        self.run_audit(principal, run, "dispatched").await;
        Ok(ExecuteResponse {
            run_id: run.to_string(),
            state: "RUNNING".into(),
            detail: "sent to the device; the result arrives when it reports".into(),
            ..ExecuteResponse::default()
        })
    }
}

/// The device-facing service, mounted only on the remote mTLS listener.
#[derive(Clone)]
pub(crate) struct DeviceTools(pub(crate) Svc);

impl DeviceTools {
    /// Authenticates the device and checks the id it names is itself.
    async fn me<T>(
        &self,
        req: &Request<T>,
        id: &str,
        action: &str,
    ) -> Result<(String, String), Status> {
        let Caller::Device {
            fingerprint,
            principal,
        } = self.0.caller(req).await?
        else {
            return Err(Status::permission_denied(
                "only a paired device may call this",
            ));
        };
        let me = crate::tls::fingerprint_hex(&fingerprint);
        if me != id {
            return Err(Status::permission_denied(
                "device_id does not match the caller",
            ));
        }
        crate::stream::authorize(&self.0.0, &principal, action).await?;
        Ok((principal, me))
    }

    fn take(&self, device: &str, adapters: &[String]) -> Option<Taken> {
        let mut t = self.0.0.device_tasks.lock();
        let (run, p) = t
            .iter_mut()
            .filter(|(_, p)| {
                p.device == device
                    && p.dispatched.is_some()
                    && p.claimed.is_none()
                    && adapters.iter().any(|a| a == p.tool.name)
            })
            .min_by_key(|(_, p)| p.dispatched)?;
        p.claimed = Some(Instant::now());
        Some((*run, p.principal.clone(), p.tool, p.args.clone()))
    }
}

#[tonic::async_trait]
impl DeviceToolService for DeviceTools {
    async fn claim(
        &self,
        req: Request<ClaimDeviceTaskRequest>,
    ) -> Result<Response<ClaimDeviceTaskResponse>, Status> {
        let r = req.get_ref().clone();
        let (principal, device) = self.me(&req, &r.device_id, "device.claim").await?;
        let d = &self.0.0;
        let deadline =
            Instant::now() + Duration::from_secs(u64::from(r.wait_seconds.min(MAX_WAIT_SECS)));
        loop {
            d.sweep_device_tasks().await;
            let notified = d.device_tasks.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if let Some((run, owner, m, args)) = self.take(&device, &r.adapters) {
                let now = d.clock.now();
                let digest = tool::sha256_hex(&tool::canonical_args(&args));
                let Some(token) = d.tool_caps.issue(
                    &Binding {
                        principal: &owner,
                        run,
                        tool: m.name,
                        target: &device,
                        args_sha256: &digest,
                    },
                    now.unix_timestamp(),
                ) else {
                    return Err(Status::unavailable("capability tokens are unavailable"));
                };
                let params = hex32(&action_digest(
                    &format!("tool.{}", m.name),
                    &device,
                    &tool::canonical_args(&args),
                ));
                d.run_audit(&principal, run, "claimed").await;
                return Ok(Response::new(ClaimDeviceTaskResponse {
                    has_task: true,
                    task: Some(DeviceTask {
                        run_id: run.to_string(),
                        adapter: m.name.into(),
                        args: args
                            .into_iter()
                            .map(|(name, value)| ToolArg { name, value })
                            .collect(),
                        params_digest: params,
                        capability_token: token,
                        expires_at: Some(prost_types::Timestamp {
                            seconds: now.unix_timestamp() + crate::tool_cap::TTL_SECS,
                            nanos: 0,
                        }),
                        timeout_ms: m.timeout_ms,
                    }),
                }));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(Response::new(ClaimDeviceTaskResponse::default()));
            }
            let _ = tokio::time::timeout(left, notified).await;
        }
    }

    async fn report(
        &self,
        req: Request<ReportDeviceTaskRequest>,
    ) -> Result<Response<ReportDeviceTaskResponse>, Status> {
        let r = req.get_ref().clone();
        let (principal, device) = self.me(&req, &r.device_id, "device.report").await?;
        let d = &self.0.0;
        let run = Uuid::parse_str(&r.run_id).map_err(|_| Status::invalid_argument("run_id"))?;
        d.sweep_device_tasks().await;
        let (owner, m, args) = {
            let t = d.device_tasks.lock();
            let p = t
                .get(&run)
                .filter(|p| p.device == device && p.claimed.is_some())
                .ok_or_else(|| Status::not_found("no claimed task for this device and run"))?;
            (p.principal.clone(), p.tool, p.args.clone())
        };
        let digest = tool::sha256_hex(&tool::canonical_args(&args));
        let verdict = d.tool_caps.verify(
            (!r.capability_token.is_empty()).then_some(r.capability_token.as_str()),
            &Binding {
                principal: &owner,
                run,
                tool: m.name,
                target: &device,
                args_sha256: &digest,
            },
            d.clock.now().unix_timestamp(),
        );
        if verdict.is_err() {
            d.run_audit(&principal, run, "report_denied").await;
            return Err(Status::permission_denied("capability token refused"));
        }
        d.device_tasks.forget(run);
        let now = d.clock.now();
        let clip = |s: &str| tool::cap(&tool::redact(s).0, MAX_DETAIL).0;
        let (to, detail, ok, shown) = match r.status {
            1 => {
                if device_tool::postcondition_ok(m.name, &args, &r.observed_value) {
                    (
                        "SUCCEEDED",
                        format!("previous={}", clip(&r.previous_value)),
                        true,
                        "SUCCEEDED",
                    )
                } else {
                    ("FAILED", "postcondition_failed".to_owned(), false, "FAILED")
                }
            }
            3 => (
                "FAILED",
                format!("refused by the device: {}", clip(&r.detail)),
                false,
                "REFUSED",
            ),
            _ => (
                "FAILED",
                format!("failed on the device: {}", clip(&r.detail)),
                false,
                "FAILED",
            ),
        };
        if to == "SUCCEEDED" {
            d.store
                .transition_tool_run(run, "RUNNING", "VERIFYING", None, None, now)
                .await
                .map_err(|_| Status::failed_precondition("the run is not running"))?;
            d.store
                .transition_tool_run(run, "VERIFYING", "SUCCEEDED", None, Some(&detail), now)
                .await
                .map_err(|_| Status::unavailable("run store unavailable"))?;
        } else {
            d.store
                .transition_tool_run(run, "RUNNING", "FAILED", None, Some(&detail), now)
                .await
                .map_err(|_| Status::failed_precondition("the run is not running"))?;
        }
        d.run_audit(&principal, run, to).await;
        Ok(Response::new(ReportDeviceTaskResponse {
            run_state: shown.into(),
            postcondition_ok: ok,
        }))
    }
}

fn hex32(d: &[u8; 32]) -> String {
    use std::fmt::Write;
    d.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}
