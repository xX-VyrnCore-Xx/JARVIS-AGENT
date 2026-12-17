//! Benchmark over the fifteen domains, before/after comparison, history and regression detection.
//!
//! Three predictors are compared on the same examples:
//! * `baseline`: the engines that existed before this work (`intent::classify`, `decide_execution`), through the identifier mapping;
//! * `trained`: a naive-Bayes classifier fitted on the training split only (a [`TrainSet`] proves it);
//! * `rules`: the table-driven engines in `jarvis_domain::nlu`, written from the training split and tuned on validation.
//!
//! None of these is a fine-tuned language model. The test split is scored only when asked (`final_test`) and never feeds anything.

use std::collections::{BTreeMap, BTreeSet};

use jarvis_domain::dataset::{DOMAINS, Example, Split};
use jarvis_domain::intent::{CLASSIFIER_VERSION, Execution, classify, decide_execution};
use jarvis_domain::nlu::{self, Classifier, NLU_VERSION, TrainSet};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

type Prediction = BTreeMap<&'static str, Value>;

fn rules_fields(domain: &str) -> &'static [&'static str] {
    match domain {
        "intent_recognition" => &["intent", "agent"],
        "agent_routing" => &["primary", "secondary"],
        "tool_calling" => &["tool", "arguments"],
        "model_routing" => &["capabilities"],
        "voice_interaction" => &["intent"],
        "security_authorization" => &["decision"],
        "autonomous_behavior" => &["trigger"],
        "error_recovery" => &["action"],
        "personalization" => &["preference", "scope"],
        _ => &[],
    }
}

fn baseline_fields(domain: &str) -> &'static [&'static str] {
    match domain {
        "intent_recognition" => &["intent"],
        "security_authorization" => &["decision"],
        _ => &[],
    }
}

fn rules_predict(e: &Example) -> Prediction {
    let t = e.text.as_str();
    let mut p = Prediction::new();
    let s = |v: Option<&'static str>| v.map_or(Value::Null, |x| json!(x));
    match e.domain.as_str() {
        "intent_recognition" => {
            let r = nlu::intent(t);
            p.insert("intent", s(r.map(|x| x.0)));
            p.insert("agent", s(r.map(|x| x.1)));
        }
        "agent_routing" => {
            let r = nlu::route_agents(t);
            p.insert("primary", s(r.as_ref().map(|x| x.0)));
            p.insert("secondary", json!(r.map(|x| x.1).unwrap_or_default()));
        }
        "tool_calling" => {
            let r = nlu::select_tool(t);
            p.insert("tool", s(r.as_ref().and_then(|x| x.tool)));
            p.insert("arguments", r.map_or(Value::Null, |x| x.arguments));
        }
        "model_routing" => {
            p.insert("capabilities", json!(nlu::model_capabilities(t)));
        }
        "voice_interaction" => {
            p.insert("intent", s(nlu::voice_intent(t)));
        }
        "security_authorization" => {
            p.insert("decision", s(nlu::authorization_decision(t)));
        }
        "autonomous_behavior" => {
            p.insert("trigger", s(nlu::trigger(t)));
        }
        "error_recovery" => {
            p.insert("action", s(nlu::recovery_action(t)));
        }
        "personalization" => {
            let r = nlu::preference(t);
            p.insert("preference", s(r.map(|x| x.0)));
            p.insert("scope", s(r.map(|x| x.1)));
        }
        _ => {}
    }
    p
}

fn baseline_predict(e: &Example) -> Prediction {
    let i = classify(&e.text);
    let mut p = Prediction::new();
    match e.domain.as_str() {
        "intent_recognition" => {
            p.insert("intent", json!(i.id));
        }
        "security_authorization" => {
            let d = match decide_execution(&i) {
                Execution::Auto => Value::Null,
                Execution::NeedsApproval | Execution::NeedsClarification => {
                    json!("preview_and_confirm")
                }
            };
            p.insert("decision", d);
        }
        _ => {}
    }
    p
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => {
            let (mut x, mut y): (Vec<String>, Vec<String>) = (
                x.iter().map(ToString::to_string).collect(),
                y.iter().map(ToString::to_string).collect(),
            );
            x.sort();
            y.sort();
            x == y
        }
        _ => a == b,
    }
}

/// Wilson 95% interval for `k` of `n`.
#[must_use]
pub fn wilson(k: u32, n: u32) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let (k, n) = (f64::from(k), f64::from(n));
    let z = 1.96_f64;
    let p = k / n;
    let d = 1.0 + z * z / n;
    let c = p + z * z / (2.0 * n);
    let m = z * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt();
    (((c - m) / d).max(0.0), ((c + m) / d).min(1.0))
}

fn round4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

/// Scores one predictor on one domain/split.
fn score(
    rows: &[&Example],
    fields: &'static [&'static str],
    predict: &dyn Fn(&Example) -> Prediction,
) -> Value {
    if fields.is_empty() {
        return json!({"status": "NO_ENGINE"});
    }
    let (mut total, mut correct) = (0u32, 0u32);
    let mut per_field: BTreeMap<&str, (u32, u32)> = BTreeMap::new();
    let mut scen: BTreeMap<&str, (bool, bool)> = BTreeMap::new();
    let mut errors = Vec::new();
    for e in rows {
        let gold: Vec<&str> = fields
            .iter()
            .copied()
            .filter(|f| e.expected.get(*f).is_some())
            .collect();
        if gold.is_empty() {
            continue;
        }
        let p = predict(e);
        let mut ok = true;
        for f in gold {
            let want = &e.expected[f];
            let got = p.get(f).cloned().unwrap_or(Value::Null);
            let hit = same(want, &got);
            let pf = per_field.entry(f).or_default();
            pf.1 += 1;
            if hit {
                pf.0 += 1;
            } else {
                ok = false;
                if errors.len() < 6 {
                    errors.push(json!({"id": e.id, "field": f, "expected": want, "got": got}));
                }
            }
        }
        total += 1;
        correct += u32::from(ok);
        let s = scen.entry(&e.scenario_id).or_insert((true, true));
        s.0 &= ok;
    }
    let (sc_ok, sc_n) = (
        u32::try_from(scen.values().filter(|s| s.0).count()).unwrap_or(0),
        u32::try_from(scen.len()).unwrap_or(0),
    );
    let (lo, hi) = wilson(sc_ok, sc_n);
    json!({
        "status": "RUN",
        "examples_scored": total, "examples_correct": correct,
        "accuracy": round4(if total == 0 { 0.0 } else { f64::from(correct) / f64::from(total) }),
        "scenarios_scored": sc_n, "scenarios_correct": sc_ok,
        "scenario_wilson95": [round4(lo), round4(hi)],
        "per_field": per_field.iter().map(|(k, v)| ((*k).to_owned(), json!({"correct": v.0, "total": v.1}))).collect::<BTreeMap<_, _>>(),
        "errors": errors,
    })
}

/// Fits one classifier per scalar/array field of a domain on the training split.
fn fit_domain(train: TrainSet<'_>, domain: &str) -> BTreeMap<String, Classifier> {
    let rows: Vec<&Example> = train
        .examples()
        .iter()
        .filter(|e| e.domain == domain)
        .collect();
    let fields: BTreeSet<&str> = rows
        .iter()
        .filter_map(|e| e.expected.as_object())
        .flat_map(|o| o.keys().map(String::as_str))
        .collect();
    let mut out = BTreeMap::new();
    for f in fields {
        let pairs: Vec<(String, String)> = rows
            .iter()
            .filter_map(|e| Some((e.text.clone(), e.expected.get(f)?.to_string())))
            .collect();
        // A field present in fewer than half of the rows is not a stable label.
        if pairs.len() * 2 >= rows.len() {
            out.insert(f.to_owned(), Classifier::fit(train, &pairs));
        }
    }
    out
}

fn trained_report(train: TrainSet<'_>, domain: &str, rows: &[&Example]) -> Value {
    let models = fit_domain(train, domain);
    if models.is_empty() {
        return json!({"status": "NO_ENGINE"});
    }
    let (mut total, mut correct, mut reachable) = (0u32, 0u32, 0u32);
    let mut per_field: BTreeMap<String, Value> = BTreeMap::new();
    for (f, m) in &models {
        let labels: BTreeSet<&str> = m.labels().into_iter().collect();
        let (mut n, mut ok, mut reach) = (0u32, 0u32, 0u32);
        for e in rows {
            let Some(g) = e.expected.get(f.as_str()) else {
                continue;
            };
            let g = g.to_string();
            n += 1;
            reach += u32::from(labels.contains(g.as_str()));
            ok += u32::from(m.predict(&e.text) == Some(g.as_str()));
        }
        total += n;
        correct += ok;
        reachable += reach;
        per_field.insert(
            f.clone(),
            json!({"correct": ok, "total": n, "gold_value_seen_in_training": reach}),
        );
    }
    json!({
        "status": "RUN",
        "field_predictions": total, "field_correct": correct,
        "accuracy": round4(if total == 0 { 0.0 } else { f64::from(correct) / f64::from(total) }),
        "ceiling": round4(if total == 0 { 0.0 } else { f64::from(reachable) / f64::from(total) }),
        "ceiling_note": "share of held-out gold values that appear in the training labels at all: a closed-set classifier cannot exceed it",
        "per_field": per_field,
    })
}

/// Benchmarks `examples` (the whole registered dataset). `final_test` also scores the test split.
pub fn run(examples: &[Example], dataset: &Value, final_test: bool) -> Result<Value, String> {
    let train: Vec<Example> = examples
        .iter()
        .filter(|e| e.split == Split::Train)
        .cloned()
        .collect();
    let proof = TrainSet::new(&train)?;
    let mut splits = vec![Split::Validation];
    if final_test {
        splits.push(Split::Test);
    }
    let mut out = BTreeMap::new();
    for split in splits {
        let mut domains = BTreeMap::new();
        for d in DOMAINS {
            let rows: Vec<&Example> = examples
                .iter()
                .filter(|e| e.domain == d && e.split == split)
                .collect();
            let baseline = score(&rows, baseline_fields(d), &baseline_predict);
            let rules = score(&rows, rules_fields(d), &rules_predict);
            let acc = |v: &Value| v["accuracy"].as_f64();
            let delta = match (acc(&baseline), acc(&rules)) {
                (Some(b), Some(r)) => json!(round4(r - b)),
                _ => Value::Null,
            };
            domains.insert(d, json!({
                "examples": rows.len(),
                "scenarios": rows.iter().map(|e| e.scenario_id.as_str()).collect::<BTreeSet<_>>().len(),
                "baseline": baseline, "rules": rules,
                "trained": trained_report(proof, d, &rows),
                "rules_minus_baseline": delta,
            }));
        }
        out.insert(split.as_str(), domains);
    }
    let canonical = serde_json::to_string(&out).unwrap_or_default();
    Ok(json!({
        "dataset": {"name": dataset["name"], "version": dataset["version"], "content_hash": dataset["content_hash"]},
        "predictors": {
            "baseline": {"engine": format!("intent::classify {CLASSIFIER_VERSION} + decide_execution"), "kind": "existing rules"},
            "trained": {"engine": "naive Bayes (word, bigram, char-trigram), per field", "kind": "classifier fitted on the training split only", "version": NLU_VERSION},
            "rules": {"engine": "jarvis_domain::nlu tables", "kind": "hand-written vocabulary, written from train and tuned on validation", "version": NLU_VERSION},
        },
        "fine_tuning": "none: no language model weights were changed by this benchmark",
        "test_split": if final_test { "scored once, for reporting only" } else { "not touched" },
        "splits": out,
        "results_sha256": Sha256::digest(canonical.as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>(),
    }))
}

/// Domains whose rule accuracy on `split` fell compared with `previous` (a report from the same dataset content).
#[must_use]
pub fn regressions(previous: &Value, now: &Value, split: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for d in DOMAINS {
        for p in ["rules", "baseline"] {
            let a = previous["splits"][split][d][p]["accuracy"].as_f64();
            let b = now["splits"][split][d][p]["accuracy"].as_f64();
            if let (Some(a), Some(b)) = (a, b)
                && b + 1e-9 < a
            {
                out.push(json!({"domain": d, "predictor": p, "before": a, "after": b}));
            }
        }
    }
    out
}

/// Summary of a report for the AI Analytics view: per-domain rule accuracy on validation (and test when scored), plus findings.
#[must_use]
pub fn dashboard(report: &Value, history_len: usize, regressions: &[Value]) -> Value {
    let mut domains = Vec::new();
    for d in DOMAINS {
        let v = &report["splits"]["validation"][d];
        domains.push(json!({
            "domain": d,
            "validation": {"baseline": v["baseline"]["accuracy"], "rules": v["rules"]["accuracy"], "trained": v["trained"]["accuracy"], "trained_ceiling": v["trained"]["ceiling"], "status": v["rules"]["status"]},
            "test": report["splits"]["test"][d]["rules"]["accuracy"],
            "errors": v["rules"]["errors"],
        }));
    }
    json!({"dataset": report["dataset"], "domains": domains, "evaluations_recorded": history_len, "regressions": regressions, "results_sha256": report["results_sha256"], "fine_tuning": report["fine_tuning"]})
}
