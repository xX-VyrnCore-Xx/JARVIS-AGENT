//! `jarvis-eval run <eval-dir> [--out report.json]`: the deterministic release gate (exit 1 when it fails).
//! `jarvis-eval dataset import|verify ...`, `jarvis-eval bench ...`: dataset registry and benchmark over the fifteen domains.
use std::path::PathBuf;
use std::process::ExitCode;

use serde_json::{Value, json};

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn fail(msg: &str) -> ExitCode {
    eprintln!("{msg}");
    ExitCode::from(2)
}

fn dataset_cmd(args: &[String]) -> ExitCode {
    let Some(reg) = flag(args, "--registry").map(PathBuf::from) else {
        return fail(
            "usage: jarvis-eval dataset import <dir> --registry <dir> --name N --version V [--parent P] | verify --registry <dir> --name N",
        );
    };
    match args.first().map(String::as_str) {
        Some("import") => {
            let (Some(src), Some(name), Some(version)) =
                (args.get(1), flag(args, "--name"), flag(args, "--version"))
            else {
                return fail("import needs <dir> --name --version");
            };
            match jarvis_eval::registry::import_dataset(
                &reg,
                &PathBuf::from(src),
                &name,
                &version,
                flag(args, "--parent").as_deref(),
            ) {
                Ok(e) => {
                    println!("{}", serde_json::to_string_pretty(&e).unwrap_or_default());
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&format!("import refused: {e}")),
            }
        }
        Some("semantic") => {
            let (Some(name), Some(dir)) = (flag(args, "--name"), flag(args, "--model-dir")) else {
                return fail("semantic needs --name --model-dir <e5 weights dir>");
            };
            let rows = match jarvis_eval::registry::load_dataset(
                &reg,
                &name,
                flag(args, "--version").as_deref(),
            ) {
                Ok((rows, _)) => rows,
                Err(e) => return fail(&format!("cannot load the dataset: {e}")),
            };
            let embedder = match jarvis_embed::Embedder::load(&PathBuf::from(dir)) {
                Ok(m) => m,
                Err(e) => return fail(&format!("cannot load the embedding model: {e}")),
            };
            match jarvis_eval::semantic::report(&rows, &embedder) {
                Ok(v) => {
                    let text = serde_json::to_string_pretty(&v).unwrap_or_default();
                    if let Some(Err(e)) = flag(args, "--out").map(|p| std::fs::write(p, &text)) {
                        return fail(&format!("cannot write the report: {e}"));
                    }
                    println!("{text}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&format!("embedding failed: {e}")),
            }
        }
        Some("verify") => {
            let Some(name) = flag(args, "--name") else {
                return fail("verify needs --name");
            };
            match jarvis_eval::registry::load_dataset(
                &reg,
                &name,
                flag(args, "--version").as_deref(),
            ) {
                Ok((rows, e)) => {
                    println!(
                        "{name}@{} verified: {} examples, content {}",
                        e["version"].as_str().unwrap_or("?"),
                        rows.len(),
                        e["content_hash"].as_str().unwrap_or("?")
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&format!("verification failed: {e}")),
            }
        }
        _ => fail("dataset: import | verify"),
    }
}

fn bench_cmd(args: &[String]) -> ExitCode {
    let (Some(reg), Some(name)) = (
        flag(args, "--registry").map(PathBuf::from),
        flag(args, "--name"),
    ) else {
        return fail(
            "usage: jarvis-eval bench --registry <dir> --name N [--version V] [--final] [--history <dir>] [--check] [--out file]",
        );
    };
    let (rows, entry) = match jarvis_eval::registry::load_dataset(
        &reg,
        &name,
        flag(args, "--version").as_deref(),
    ) {
        Ok(x) => x,
        Err(e) => return fail(&format!("dataset: {e}")),
    };
    let final_test = args.iter().any(|a| a == "--final");
    let report = match jarvis_eval::bench::run(&rows, &entry, final_test) {
        Ok(r) => r,
        Err(e) => return fail(&format!("benchmark: {e}")),
    };
    let mut regressions = Vec::new();
    if let Some(dir) = flag(args, "--history").map(PathBuf::from) {
        let file = dir.join("bench.jsonl");
        let previous: Vec<Value> = std::fs::read_to_string(&file)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        let mut history_len = previous.len();
        if let Some(last) = previous
            .iter()
            .rev()
            .find(|p| p["report"]["dataset"]["name"] == entry["name"])
        {
            regressions = jarvis_eval::bench::regressions(&last["report"], &report, "validation");
        }
        if args.iter().any(|a| a == "--record") {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let line = json!({"recorded_unix": now, "report": report});
            let mut text = std::fs::read_to_string(&file).unwrap_or_default();
            text.push_str(&format!("{line}\n"));
            if std::fs::create_dir_all(&dir)
                .and_then(|()| std::fs::write(&file, text))
                .is_err()
            {
                return fail("cannot write the history");
            }
            history_len += 1;
            let dash = jarvis_eval::bench::dashboard(&report, history_len, &regressions);
            if std::fs::write(
                dir.join("latest.json"),
                serde_json::to_string_pretty(&dash).unwrap_or_default(),
            )
            .is_err()
            {
                return fail("cannot write latest.json");
            }
        }
    }
    let out = json!({"report": report, "regressions_vs_previous": regressions});
    let text = serde_json::to_string_pretty(&out).unwrap_or_default();
    if let Some(p) = flag(args, "--out")
        && std::fs::write(&p, &text).is_err()
    {
        return fail("cannot write the report");
    }
    println!("{text}");
    if args.iter().any(|a| a == "--check") && !regressions.is_empty() {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// `jarvis-eval memory --data <json> --model-dir <e5 dir> [--floor f --margin m] [--out file]`.
fn memory_cmd(args: &[String]) -> ExitCode {
    let (Some(data), Some(dir)) = (flag(args, "--data"), flag(args, "--model-dir")) else {
        return fail("memory needs --data <memory_retrieval.json> --model-dir <e5 dir>");
    };
    let parse = |n: &str, d: f32| flag(args, n).and_then(|v| v.parse().ok()).unwrap_or(d);
    let gate = jarvis_domain::memory::SemanticGate {
        floor: parse("--floor", 0.82),
        margin: parse("--margin", 0.03),
    };
    let data: Value = match std::fs::read_to_string(&data)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
    {
        Ok(v) => v,
        Err(e) => return fail(&format!("cannot read the data: {e}")),
    };
    let embedder = match jarvis_embed::Embedder::load(&PathBuf::from(dir)) {
        Ok(m) => m,
        Err(e) => return fail(&format!("cannot load the embedding model: {e}")),
    };
    match jarvis_eval::memory_eval::report(&data, &embedder, gate) {
        Ok(v) => {
            let text = serde_json::to_string_pretty(&v).unwrap_or_default();
            if let Some(Err(e)) = flag(args, "--out").map(|p| std::fs::write(p, &text)) {
                return fail(&format!("cannot write the report: {e}"));
            }
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(e) => fail(&format!("evaluation failed: {e}")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("dataset") => dataset_cmd(&args[1..]),
        Some("bench") => bench_cmd(&args[1..]),
        Some("memory") => memory_cmd(&args[1..]),
        Some("run") if args.len() >= 2 => {
            let root = PathBuf::from(&args[1]);
            let out = flag(&args, "--out").map(PathBuf::from);
            match jarvis_eval::run(&root, &jarvis_eval::Real) {
                Err(e) => fail(&format!("evaluation harness error: {e}")),
                Ok(report) => {
                    let text = serde_json::to_string_pretty(&report).unwrap_or_default();
                    if let Some(Err(e)) = out.as_ref().map(|p| std::fs::write(p, &text)) {
                        return fail(&format!("cannot write the report: {e}"));
                    }
                    println!("{text}");
                    if report["results"]["gate"] == "PASS" {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    }
                }
            }
        }
        _ => fail("usage: jarvis-eval run <eval-dir> [--out f] | dataset ... | bench ..."),
    }
}
