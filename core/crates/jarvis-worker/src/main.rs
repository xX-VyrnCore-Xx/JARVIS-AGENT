//! `jarvis-worker --socket <path> --principal <id> [--worker-id <id>] [--lease-secs 6] [--idle-exit-ms N]`

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use jarvis_worker::{Step, connect, run_once};

#[tokio::main]
async fn main() -> ExitCode {
    let mut socket = None;
    let mut principal = None;
    let mut worker_id = format!("worker-{}", std::process::id());
    let mut lease = 6u32;
    let mut idle_exit: Option<u64> = None;
    let mut a = std::env::args().skip(1);
    while let Some(k) = a.next() {
        let v = a.next();
        match (k.as_str(), v) {
            ("--socket", Some(v)) => socket = Some(PathBuf::from(v)),
            ("--principal", Some(v)) => principal = Some(v),
            ("--worker-id", Some(v)) => worker_id = v,
            ("--lease-secs", Some(v)) => lease = v.parse().unwrap_or(6),
            ("--idle-exit-ms", Some(v)) => idle_exit = v.parse().ok(),
            _ => {
                eprintln!(
                    "usage: jarvis-worker --socket <path> --principal <id> [--worker-id id] [--lease-secs n] [--idle-exit-ms n]"
                );
                return ExitCode::from(2);
            }
        }
    }
    let (Some(socket), Some(principal)) = (socket, principal) else {
        eprintln!("--socket and --principal are required");
        return ExitCode::from(2);
    };
    let ch = match connect(&socket).await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cannot reach the Core: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut idle_since = Instant::now();
    loop {
        match run_once(ch.clone(), &principal, &worker_id, lease).await {
            Ok(Step::Done(_)) => idle_since = Instant::now(),
            Ok(Step::Idle) => {
                if idle_exit.is_some_and(|ms| idle_since.elapsed() > Duration::from_millis(ms)) {
                    return ExitCode::SUCCESS;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(e) => {
                eprintln!("worker error: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
}
