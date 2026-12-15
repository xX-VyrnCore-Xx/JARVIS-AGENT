//! Reference worker. It talks to the Core only through `WorkerService` on a dedicated socket.
//!
//! Built-in kind `fs.append_line` appends one line to a file as its external effect. Its params are
//! four newline-separated fields: `path`, `line`, `stall_before_ms`, `stall_after_ms`. The two
//! stall fields are fault-injection hooks for crash testing: they widen the window between
//! "intent journaled", "effect performed" and "effect confirmed" so a test can SIGKILL the worker
//! inside each window. Production tasks pass `0` for both.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use hyper_util::rt::TokioIo;
use jarvis_contracts::v1::{
    AttemptOutcomeKind, ClaimTaskRequest, EffectRequest, HeartbeatRequest, ReportAttemptRequest,
    worker_service_client::WorkerServiceClient,
};
use tokio::net::UnixStream;
use tonic::transport::{Channel, Endpoint};
use tower::service_fn;

/// Worker errors.
#[derive(Debug, thiserror::Error)]
pub enum WorkerError {
    /// Could not reach the Core's worker socket.
    #[error("transport: {0}")]
    Transport(#[from] tonic::transport::Error),
    /// The Core refused or failed a call.
    #[error("rpc: {0}")]
    Rpc(#[from] tonic::Status),
    /// Local effect failure.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// Connects to the worker socket.
pub async fn connect(socket: &Path) -> Result<Channel, WorkerError> {
    let p = socket.to_path_buf();
    Ok(Endpoint::try_from("http://[::]:50051")
        .map_err(WorkerError::Transport)?
        .connect_with_connector(service_fn(move |_| {
            let p = p.clone();
            async move { Ok::<_, std::io::Error>(TokioIo::new(UnixStream::connect(p).await?)) }
        }))
        .await?)
}

/// Whether `line` is present in `path` (how an operator observes whether the effect happened).
#[must_use]
pub fn observe_append(path: &Path, line: &str) -> bool {
    std::fs::read_to_string(path).is_ok_and(|s| s.lines().any(|l| l == line))
}

/// Result of one poll.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// No task was available.
    Idle,
    /// A task was processed and reported.
    Done(String),
}

/// Claims at most one task, runs it and reports the result.
pub async fn run_once(
    ch: Channel,
    principal: &str,
    worker_id: &str,
    lease_seconds: u32,
) -> Result<Step, WorkerError> {
    let mut c = WorkerServiceClient::new(ch);
    let claim = c
        .claim_task(ClaimTaskRequest {
            principal_id: principal.into(),
            worker_id: worker_id.into(),
            lease_seconds,
        })
        .await?
        .into_inner();
    if !claim.has_task {
        return Ok(Step::Idle);
    }
    // Keep the lease alive while working; a lost lease stops the heartbeat and the worker's next
    // mutation is refused by the Core.
    let hb = {
        let (mut c, p, a, t) = (
            c.clone(),
            principal.to_owned(),
            claim.attempt_id.clone(),
            claim.fencing_token,
        );
        tokio::spawn(async move {
            let mut tick =
                tokio::time::interval(Duration::from_millis(u64::from(lease_seconds) * 1000 / 3));
            tick.tick().await;
            loop {
                tick.tick().await;
                let r = c
                    .heartbeat(HeartbeatRequest {
                        principal_id: p.clone(),
                        attempt_id: a.clone(),
                        fencing_token: t,
                        lease_seconds,
                    })
                    .await;
                if r.is_err() {
                    return;
                }
            }
        })
    };
    let outcome = execute(&mut c, principal, &claim).await;
    hb.abort();
    let kind = match outcome {
        Ok(()) => AttemptOutcomeKind::Succeeded,
        Err(Failure::Permanent) => AttemptOutcomeKind::PermanentFailure,
        Err(Failure::Transient) => AttemptOutcomeKind::TransientFailure,
    };
    let r = c
        .report_attempt(ReportAttemptRequest {
            principal_id: principal.into(),
            attempt_id: claim.attempt_id,
            fencing_token: claim.fencing_token,
            outcome: kind as i32,
        })
        .await?
        .into_inner();
    Ok(Step::Done(r.task_state))
}

enum Failure {
    Permanent,
    Transient,
}

async fn execute(
    c: &mut WorkerServiceClient<Channel>,
    principal: &str,
    claim: &jarvis_contracts::v1::ClaimTaskResponse,
) -> Result<(), Failure> {
    if claim.kind != "fs.append_line" {
        return Err(Failure::Permanent);
    }
    let f: Vec<&str> = claim.params.split('\n').collect();
    let [path, line, before, after] = f[..] else {
        return Err(Failure::Permanent);
    };
    let (before, after): (u64, u64) = (
        before.parse().map_err(|_| Failure::Permanent)?,
        after.parse().map_err(|_| Failure::Permanent)?,
    );
    let req = EffectRequest {
        principal_id: principal.into(),
        attempt_id: claim.attempt_id.clone(),
        fencing_token: claim.fencing_token,
        idempotency_key: "append-line".into(),
    };
    let gate = c
        .begin_effect(req.clone())
        .await
        .map_err(|_| Failure::Transient)?
        .into_inner();
    if !gate.already_confirmed {
        tokio::time::sleep(Duration::from_millis(before)).await;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|_| Failure::Transient)?;
        writeln!(file, "{line}")
            .and_then(|()| file.sync_all())
            .map_err(|_| Failure::Transient)?;
        tokio::time::sleep(Duration::from_millis(after)).await;
        c.confirm_effect(req)
            .await
            .map_err(|_| Failure::Transient)?;
    }
    Ok(())
}
