//! `jarvis-eval run <eval-dir> [--out report.json]`: exits 1 when the release gate fails.
use std::path::PathBuf;

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("run") || args.len() < 2 {
        eprintln!("usage: jarvis-eval run <eval-dir> [--out <report.json>]");
        return std::process::ExitCode::from(2);
    }
    let root = PathBuf::from(&args[1]);
    let out = args
        .iter()
        .position(|a| a == "--out")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    match jarvis_eval::run(&root, &jarvis_eval::Real) {
        Err(e) => {
            eprintln!("evaluation harness error: {e}");
            std::process::ExitCode::from(2)
        }
        Ok(report) => {
            let text = serde_json::to_string_pretty(&report).unwrap_or_default();
            if let Some(Err(e)) = out.as_ref().map(|p| std::fs::write(p, &text)) {
                eprintln!("cannot write the report: {e}");
                return std::process::ExitCode::from(2);
            }
            println!("{text}");
            if report["results"]["gate"] == "PASS" {
                std::process::ExitCode::SUCCESS
            } else {
                std::process::ExitCode::FAILURE
            }
        }
    }
}
