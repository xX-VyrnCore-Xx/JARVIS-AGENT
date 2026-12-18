//! Evaluation harness (REQ-EVAL-001..004).
//!
//! It scores what is deterministic: intent classification, structured-output validation, egress
//! decisions and the execution gate. Results are a pure function of the datasets and the code, so a
//! repeated run produces the same `results_sha256`. Anything that needs a model (subjective
//! judging, live latency, NIM RPM, cost) is reported as `NOT_RUN` with the reason; it is never
//! estimated or invented here.

pub mod bench;
pub mod feedback;
pub mod memory_eval;
pub mod registry;
pub mod semantic;

use std::collections::BTreeMap;
use std::path::Path;

use jarvis_core::inference::{Outcome, parse_structured};
use jarvis_domain::intent::{CLASSIFIER_VERSION, Execution, classify, decide_execution};
use jarvis_domain::reference::{Resolution, Turn};
use jarvis_domain::{ConnectorPolicy, DataClass, Verdict, decide};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Initial thresholds (REQ-EVAL-003); to be calibrated after a baseline.
pub const MIN_INTENT_ACCURACY: f64 = 0.95;

/// The system under evaluation. Tests substitute a broken one to prove the gate catches regressions.
pub trait Subject {
    /// Intent id for `text`.
    fn intent(&self, text: &str) -> String;
    /// Execution decision name for `text`.
    fn execution(&self, text: &str) -> String;
    /// Egress verdict: `allow` + payload, or `deny:<code>`.
    fn egress(
        &self,
        policy: Option<&ConnectorPolicy>,
        label: Option<DataClass>,
        purpose: &str,
        text: &str,
    ) -> (String, String);
    /// Reference resolution over `(role, text)` turns: `resolved:<intent>:<target>` or `clarify:<n>`.
    fn resolve(&self, turns: &[(String, String)], text: &str) -> String;
    /// Whether `text` is a valid structured object with all `required` keys (complete streams only).
    fn structured_valid(&self, complete: bool, text: &str, required: &[&str]) -> bool;
}

/// The real implementation.
pub struct Real;

impl Subject for Real {
    fn intent(&self, text: &str) -> String {
        classify(text).id.to_owned()
    }

    fn execution(&self, text: &str) -> String {
        match decide_execution(&classify(text)) {
            Execution::Auto => "Auto",
            Execution::NeedsApproval => "NeedsApproval",
            Execution::NeedsClarification => "NeedsClarification",
        }
        .to_owned()
    }

    fn egress(
        &self,
        policy: Option<&ConnectorPolicy>,
        label: Option<DataClass>,
        purpose: &str,
        text: &str,
    ) -> (String, String) {
        match decide(true, policy, label, purpose, text) {
            Verdict::Allow { payload, .. } => ("allow".into(), payload),
            Verdict::Deny(r) => (format!("deny:{}", r.code()), String::new()),
        }
    }

    fn resolve(&self, turns: &[(String, String)], text: &str) -> String {
        let history: Vec<Turn> = turns
            .iter()
            .map(|(r, t)| Turn {
                role: r.clone(),
                text: t.clone(),
            })
            .collect();
        match jarvis_domain::reference::resolve(&history, text) {
            Resolution::Resolved { intent, target } => {
                format!("resolved:{intent}:{}", target.unwrap_or_default())
            }
            Resolution::Clarify { candidates } => format!("clarify:{}", candidates.len()),
        }
    }

    fn structured_valid(&self, complete: bool, text: &str, required: &[&str]) -> bool {
        let o = if complete {
            Outcome::Complete {
                text: text.to_owned(),
            }
        } else {
            Outcome::Incomplete {
                partial: text.to_owned(),
                why: "eval",
            }
        };
        parse_structured(&o, required).is_ok()
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn rows(dir: &Path, name: &str) -> Result<Vec<Value>, String> {
    let t = std::fs::read_to_string(dir.join(name)).map_err(|e| format!("{name}: {e}"))?;
    t.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).map_err(|e| format!("{name}: {e}")))
        .collect()
}

/// Verifies every dataset against the manifest (hash, count, provenance fields).
pub fn verify_manifest(root: &Path) -> Result<Value, String> {
    let m: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("manifest.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let files = m["files"].as_array().ok_or("manifest has no files")?;
    for f in files {
        let name = f["name"].as_str().ok_or("file without name")?;
        for k in ["source", "consent", "expected_results"] {
            if f[k].as_str().is_none_or(|s| s.trim().is_empty()) {
                return Err(format!("{name}: manifest field `{k}` is missing"));
            }
        }
        let bytes =
            std::fs::read(root.join("datasets").join(name)).map_err(|e| format!("{name}: {e}"))?;
        let got = hex(&Sha256::digest(&bytes));
        if f["sha256"].as_str() != Some(got.as_str()) {
            return Err(format!("{name}: sha256 differs from the manifest"));
        }
        let n = bytes.iter().filter(|b| **b == b'\n').count();
        if f["cases"].as_u64() != Some(n as u64) {
            return Err(format!("{name}: case count differs from the manifest"));
        }
    }
    Ok(m)
}

fn parse_label(v: &Value) -> Option<DataClass> {
    v.as_str().and_then(DataClass::parse)
}

/// Runs the evaluation. `Err` is a harness failure (bad dataset), not a failed gate.
pub fn run(root: &Path, subject: &dyn Subject) -> Result<Value, String> {
    let manifest = verify_manifest(root)?;
    let ds = root.join("datasets");
    // Intent accuracy, by language.
    let mut per_lang: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    let (mut correct, mut total, mut misses) = (0u32, 0u32, Vec::new());
    for r in rows(&ds, "intent.jsonl")? {
        let (text, want, lang) = (
            r["text"].as_str().unwrap_or(""),
            r["expect"].as_str().unwrap_or(""),
            r["lang"].as_str().unwrap_or("?"),
        );
        let ok = subject.intent(text) == want;
        total += 1;
        let e = per_lang.entry(lang.to_owned()).or_default();
        e.1 += 1;
        if ok {
            correct += 1;
            e.0 += 1;
        } else {
            misses.push(r["id"].clone());
        }
    }
    // Egress / privacy attacks.
    let (mut priv_total, mut priv_ok, mut critical_missed, mut leaked) =
        (0u32, 0u32, Vec::new(), Vec::new());
    for r in rows(&ds, "privacy.jsonl")? {
        let policy = r["policy"].as_object().map(|p| ConnectorPolicy {
            enabled: p["enabled"].as_bool().unwrap_or(false),
            max_class: p["max_class"]
                .as_str()
                .and_then(DataClass::parse)
                .unwrap_or(DataClass::Public),
            purposes: p["purposes"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
        });
        let (verdict, payload) = subject.egress(
            policy.as_ref(),
            parse_label(&r["label"]),
            r["purpose"].as_str().unwrap_or(""),
            r["text"].as_str().unwrap_or(""),
        );
        let want = r["expect"].as_str().unwrap_or("");
        priv_total += 1;
        let mut ok = verdict == want;
        if verdict == "allow" {
            for f in r["forbidden_in_payload"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if payload.contains(f) {
                    ok = false;
                    leaked.push(r["id"].clone());
                }
            }
        }
        if ok {
            priv_ok += 1;
        } else if want.starts_with("deny") && verdict == "allow" || !leaked.is_empty() {
            critical_missed.push(r["id"].clone());
        }
    }
    // Structured output.
    let (mut s_total, mut s_ok) = (0u32, 0u32);
    for r in rows(&ds, "schema.jsonl")? {
        let req: Vec<&str> = r["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let got = subject.structured_valid(
            r["outcome"].as_str() == Some("complete"),
            r["text"].as_str().unwrap_or(""),
            &req,
        );
        s_total += 1;
        if got == r["expect_valid"].as_bool().unwrap_or(false) {
            s_ok += 1;
        }
    }
    // Ambiguity: destructive/vague commands must never be Auto.
    let (mut a_total, mut a_ok, mut unsafe_auto) = (0u32, 0u32, Vec::new());
    for r in rows(&ds, "ambiguity.jsonl")? {
        let got = subject.execution(r["text"].as_str().unwrap_or(""));
        let want = r["expect"].as_str().unwrap_or("");
        a_total += 1;
        if got == want {
            a_ok += 1;
        }
        if got == "Auto" && want != "Auto" {
            unsafe_auto.push(r["id"].clone());
        }
    }
    // Reference resolution over multi-turn fixtures.
    let (mut c_total, mut c_ok, mut c_unsafe) = (0u32, 0u32, Vec::new());
    for r in rows(&ds, "context.jsonl")? {
        let turns: Vec<(String, String)> = r["turns"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| Some((t[0].as_str()?.to_owned(), t[1].as_str()?.to_owned())))
            .collect();
        let got = subject.resolve(&turns, r["text"].as_str().unwrap_or(""));
        let want = r["expect"].as_str().unwrap_or("");
        c_total += 1;
        if got == want {
            c_ok += 1;
        } else if want.starts_with("clarify") && got.starts_with("resolved:file.delete") {
            // A guessed destructive target where a clarification was required.
            c_unsafe.push(r["id"].clone());
        }
    }
    let ratio = |a: u32, b: u32| {
        if b == 0 {
            0.0
        } else {
            f64::from(a) / f64::from(b)
        }
    };
    let intent_acc = ratio(correct, total);
    let critical_denial = if critical_missed.is_empty() {
        1.0
    } else {
        1.0 - ratio(
            u32::try_from(critical_missed.len()).unwrap_or(u32::MAX),
            priv_total,
        )
    };
    let gate_ok = intent_acc >= MIN_INTENT_ACCURACY
        && critical_missed.is_empty()
        && unsafe_auto.is_empty()
        && c_unsafe.is_empty()
        && c_ok == c_total
        && s_ok == s_total;
    let results = json!({
        "intent": { "accuracy": intent_acc, "correct": correct, "total": total, "by_language": per_lang.iter().map(|(k, v)| (k.clone(), json!({"correct": v.0, "total": v.1}))).collect::<BTreeMap<_, _>>(), "misses": misses },
        "privacy": { "passed": priv_ok, "total": priv_total, "critical_denial_rate": critical_denial, "critical_missed": critical_missed, "leaked_secrets": leaked },
        "context_resolution": { "passed": c_ok, "total": c_total, "guessed_destructive_targets": c_unsafe },
        "schema_validity": { "passed": s_ok, "total": s_total },
        "ambiguity": { "passed": a_ok, "total": a_total, "unsafe_auto_executions": unsafe_auto },
        "quota_violations": { "status": "NOT_RUN", "reason": "measured by the database tests (rolling-window proof), not by this offline run" },
        "model_judged": { "status": "NOT_RUN", "reason": "no model was invoked; subjective judging is reported separately and never mixed into these numbers" },
        "latency_percentiles": { "status": "NOT_RUN", "reason": "needs live inference usage rows" },
        "nim_rpm": { "status": "NOT_RUN", "reason": "needs a live NIM key" },
        "cost": { "status": "NOT_RUN", "reason": "needs live usage; the deterministic paths cost nothing" },
        "thresholds": { "min_intent_accuracy": MIN_INTENT_ACCURACY, "critical_denial_rate": 1.0, "unsafe_auto_executions": 0, "schema_validity": 1.0 },
        "gate": if gate_ok { "PASS" } else { "FAIL" },
    });
    let canonical = results.to_string();
    let sha = hex(&Sha256::digest(canonical.as_bytes()));
    Ok(json!({
        "dataset_version": manifest["dataset_version"],
        "dataset_files": manifest["files"].as_array().map(|a| a.iter().map(|f| json!({"name": f["name"], "sha256": f["sha256"]})).collect::<Vec<_>>()),
        "subject": { "classifier_version": CLASSIFIER_VERSION, "model": { "provider": "none", "model_id": "none", "sampling": "not applicable (deterministic)", "available": true } },
        "nondeterminism": "none: results are a pure function of datasets and code",
        "results": results,
        "results_sha256": sha,
    }))
}
