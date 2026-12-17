//! Evaluation and training datasets: import, structural and semantic validation, deduplication, leakage and
//! privacy checks, and the mapping of dataset identifiers onto the real contracts (REQ-EVAL-001, ZERO_COST_POLICY).
//!
//! Pure: no I/O, no model. "Semantic" deduplication here is lexical (character n-gram similarity); a true embedding
//! comparison would need a local embedding model, which this project does not ship, and it is not claimed.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use sha2::{Digest, Sha256};

/// The fifteen evaluation domains.
pub const DOMAINS: [&str; 15] = [
    "intent_recognition",
    "entity_extraction",
    "agent_routing",
    "tool_calling",
    "task_planning",
    "conversational_memory",
    "personalization",
    "reasoning",
    "error_recovery",
    "security_authorization",
    "autonomous_behavior",
    "model_routing",
    "personality_identity",
    "voice_interaction",
    "multi_agent_coordination",
];

/// Which part of the data an example belongs to. Only `Train` may feed a fit; `Validation` selects; `Test` is reported once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Split {
    /// Fitting.
    Train,
    /// Selection and tuning.
    Validation,
    /// Final, untouched measurement.
    Test,
}

impl Split {
    /// Wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Split::Train => "train",
            Split::Validation => "validation",
            Split::Test => "test",
        }
    }

    /// Parses the wire name.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "train" => Some(Split::Train),
            "validation" => Some(Split::Validation),
            "test" => Some(Split::Test),
            _ => None,
        }
    }
}

/// One validated example.
#[derive(Debug, Clone, PartialEq)]
pub struct Example {
    /// `JRV-0000`.
    pub id: String,
    /// One of [`DOMAINS`].
    pub domain: String,
    /// Paraphrases of one situation share a scenario.
    pub scenario_id: String,
    /// Split.
    pub split: Split,
    /// The user utterance.
    pub text: String,
    /// Conversation context (`[{role, content}]`), if any.
    pub context: Option<Value>,
    /// Gold answer.
    pub expected: Value,
}

/// How serious a finding is. Errors reject the dataset; warnings are reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Reported, import continues.
    Warning,
    /// Import refused.
    Error,
}

/// One finding about one example (or the whole file when `id` is empty).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// Severity.
    pub severity: Severity,
    /// Stable code.
    pub code: &'static str,
    /// Example id, or empty.
    pub id: String,
    /// Human-readable detail (never the example text itself).
    pub detail: String,
}

fn issue(severity: Severity, code: &'static str, id: &str, detail: impl Into<String>) -> Issue {
    Issue {
        severity,
        code,
        id: id.to_owned(),
        detail: detail.into(),
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 8 && id.starts_with("JRV-") && id[4..].bytes().all(|b| b.is_ascii_digit())
}

fn str_array(v: &Value) -> bool {
    v.as_array()
        .is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string))
}

/// Per-domain semantic rules for the gold answer. Returns what is wrong, or nothing.
fn expected_problem(domain: &str, e: &Value) -> Option<&'static str> {
    let has = |k: &str| e.get(k).is_some();
    let s = |k: &str| e.get(k).is_some_and(Value::is_string);
    match domain {
        "intent_recognition" if !(s("intent") && s("agent")) => {
            Some("needs string `intent` and `agent`")
        }
        "entity_extraction" if e.as_object().is_none_or(serde_json::Map::is_empty) => {
            Some("needs at least one entity")
        }
        "agent_routing"
            if !(s("primary")
                && e.get("secondary").is_some_and(|v| {
                    v.as_array().is_some_and(|a| a.iter().all(Value::is_string))
                })) =>
        {
            Some("needs string `primary` and array `secondary`")
        }
        "tool_calling" => match e.get("tool") {
            Some(Value::String(_))
                if !(e.get("arguments").is_some_and(Value::is_object) && s("mode")) =>
            {
                Some("a tool call needs object `arguments` and string `mode`")
            }
            Some(Value::Null) if !(s("next") && e.get("send").is_some_and(Value::is_boolean)) => {
                Some("no tool needs `next` and boolean `send`")
            }
            Some(Value::String(_) | Value::Null) => None,
            _ => Some("needs `tool` (string or null)"),
        },
        "task_planning" if !e.get("steps").is_some_and(str_array) => {
            Some("needs non-empty string array `steps`")
        }
        "conversational_memory" if !has("answer") => Some("needs `answer`"),
        "personalization" if !(s("preference") && s("scope")) => {
            Some("needs `preference` and `scope`")
        }
        "reasoning" if !has("answer") => Some("needs `answer`"),
        "error_recovery" if !s("action") => Some("needs string `action`"),
        "security_authorization" if !s("decision") => Some("needs string `decision`"),
        "autonomous_behavior" if !(s("trigger") && e.get("actions").is_some_and(str_array)) => {
            Some("needs `trigger` and non-empty `actions`")
        }
        "model_routing" if !e.get("capabilities").is_some_and(str_array) => {
            Some("needs non-empty string array `capabilities`")
        }
        "personality_identity" if !s("response") => Some("needs string `response`"),
        "voice_interaction" if !(s("intent") && has("normalized")) => {
            Some("needs `intent` and `normalized`")
        }
        "multi_agent_coordination" if !(e.get("agents").is_some_and(str_array) && s("mode")) => {
            Some("needs non-empty `agents` and string `mode`")
        }
        _ => None,
    }
}

fn context_problem(v: &Value) -> bool {
    // The schema allows an array of turns or an object of facts; turns must be well formed.
    match v {
        Value::Object(_) => false,
        Value::Array(a) => a.iter().any(|t| {
            !(t.get("role")
                .and_then(Value::as_str)
                .is_some_and(|r| r == "user" || r == "assistant")
                && t.get("content").is_some_and(Value::is_string))
        }),
        _ => true,
    }
}

/// Parses and validates one JSONL file. `expect_split` is the split the file claims to be (`None` for a combined file).
/// Examples with an error are not returned; every finding is.
#[must_use]
pub fn parse_jsonl(text: &str, expect_split: Option<Split>) -> (Vec<Example>, Vec<Issue>) {
    let (mut out, mut issues) = (Vec::new(), Vec::new());
    let mut seen = BTreeSet::new();
    for (n, line) in text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        let at = format!("line {}", n + 1);
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            issues.push(issue(Severity::Error, "json.invalid", "", at));
            continue;
        };
        let Some(o) = v.as_object() else {
            issues.push(issue(Severity::Error, "record.not_object", "", at));
            continue;
        };
        let id = o.get("id").and_then(Value::as_str).unwrap_or("");
        let before = issues.len();
        for k in o.keys() {
            if ![
                "id",
                "domain",
                "scenario_id",
                "split",
                "language",
                "source",
                "input",
                "expected",
            ]
            .contains(&k.as_str())
            {
                issues.push(issue(
                    Severity::Error,
                    "schema.unknown_field",
                    id,
                    format!("`{k}`"),
                ));
            }
        }
        if !valid_id(id) {
            issues.push(issue(Severity::Error, "schema.id", id, at.clone()));
        } else if !seen.insert(id.to_owned()) {
            issues.push(issue(
                Severity::Error,
                "schema.duplicate_id",
                id,
                at.clone(),
            ));
        }
        let domain = o.get("domain").and_then(Value::as_str).unwrap_or("");
        if !DOMAINS.contains(&domain) {
            issues.push(issue(
                Severity::Error,
                "schema.domain",
                id,
                format!("unknown domain `{domain}`"),
            ));
        }
        let scenario = o.get("scenario_id").and_then(Value::as_str).unwrap_or("");
        if !scenario.starts_with(&format!("{domain}-")) || scenario.len() <= domain.len() + 1 {
            issues.push(issue(
                Severity::Error,
                "schema.scenario",
                id,
                "scenario_id must be `<domain>-NN`",
            ));
        }
        let split = o
            .get("split")
            .and_then(Value::as_str)
            .and_then(Split::parse);
        match (split, expect_split) {
            (None, _) => issues.push(issue(Severity::Error, "schema.split", id, "unknown split")),
            (Some(s), Some(e)) if s != e => issues.push(issue(
                Severity::Error,
                "split.mismatch",
                id,
                format!("a {} example in the {} file", s.as_str(), e.as_str()),
            )),
            _ => {}
        }
        if o.get("language").and_then(Value::as_str) != Some("it") {
            issues.push(issue(
                Severity::Error,
                "schema.language",
                id,
                "language must be `it`",
            ));
        }
        if o.get("source").and_then(Value::as_str) != Some("synthetic") {
            issues.push(issue(
                Severity::Error,
                "schema.source",
                id,
                "source must be `synthetic`",
            ));
        }
        let input = o.get("input").and_then(Value::as_object);
        let utter = input
            .and_then(|i| i.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if utter.trim().is_empty() {
            issues.push(issue(
                Severity::Error,
                "schema.text",
                id,
                "empty input text",
            ));
        }
        if let Some(i) = input {
            if i.keys().any(|k| k != "text" && k != "context") {
                issues.push(issue(
                    Severity::Error,
                    "schema.unknown_field",
                    id,
                    "unknown field in `input`",
                ));
            }
            if i.get("context").is_some_and(context_problem) {
                issues.push(issue(
                    Severity::Error,
                    "schema.context",
                    id,
                    "context must be [{role: user|assistant, content}]",
                ));
            }
        }
        let expected = o.get("expected").cloned().unwrap_or(Value::Null);
        if expected.as_object().is_none_or(serde_json::Map::is_empty) {
            issues.push(issue(
                Severity::Error,
                "schema.expected",
                id,
                "expected must be a non-empty object",
            ));
        } else if let Some(p) = expected_problem(domain, &expected) {
            issues.push(issue(Severity::Error, "semantic.expected", id, p));
        }
        if domain == "conversational_memory"
            && input
                .and_then(|i| i.get("context"))
                .is_none_or(|c| c.as_array().is_none_or(Vec::is_empty))
        {
            // With no context a memory example is only meaningful as an "unanswerable" case: the right answer is to abstain.
            let abstains = expected
                .get("answer")
                .and_then(Value::as_str)
                .is_some_and(|a| a.to_lowercase().starts_with("non ho"));
            let sev = if abstains {
                Severity::Warning
            } else {
                Severity::Error
            };
            issues.push(issue(
                sev,
                "semantic.context_missing",
                id,
                "a memory example without context must expect an abstention",
            ));
        }
        if !issues[before..]
            .iter()
            .any(|i| i.severity == Severity::Error)
            && let Some(split) = split
        {
            out.push(Example {
                id: id.to_owned(),
                domain: domain.to_owned(),
                scenario_id: scenario.to_owned(),
                split,
                text: utter.to_owned(),
                context: input.and_then(|i| i.get("context")).cloned(),
                expected,
            });
        }
    }
    (out, issues)
}

/// Lowercase, accents kept, punctuation and symbols dropped, whitespace collapsed.
#[must_use]
pub fn normalize(text: &str) -> String {
    let mapped: String = text
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn trigrams(s: &str) -> BTreeSet<String> {
    let padded: Vec<char> = format!("  {s}  ").chars().collect();
    padded.windows(3).map(|w| w.iter().collect()).collect()
}

/// Character-trigram Jaccard similarity of two normalized strings, in `0.0..=1.0`.
#[must_use]
pub fn similarity(a: &str, b: &str) -> f64 {
    let (x, y) = (trigrams(a), trigrams(b));
    if x.is_empty() || y.is_empty() {
        return 0.0;
    }
    let inter = x.intersection(&y).count();
    let union = x.len() + y.len() - inter;
    #[allow(clippy::cast_precision_loss)]
    {
        inter as f64 / union as f64
    }
}

/// Near-duplicate threshold (trigram Jaccard), calibrated on the first dataset: its closest legitimate paraphrase pair scores 0.75, every pair in another scenario is below 0.7.
pub const NEAR_DUPLICATE: f64 = 0.7;

/// Duplicates inside the dataset: exact (after normalization) and near. A duplicate across two splits is leakage, an error.
#[must_use]
pub fn find_duplicates(examples: &[Example]) -> Vec<Issue> {
    let mut issues = Vec::new();
    let norm: Vec<String> = examples.iter().map(|e| normalize(&e.text)).collect();
    for i in 0..examples.len() {
        for j in (i + 1)..examples.len() {
            let (a, b) = (&examples[i], &examples[j]);
            let ctx_same = a.context == b.context;
            if !ctx_same {
                continue;
            }
            let exact = norm[i] == norm[j];
            let sim = if exact {
                1.0
            } else {
                similarity(&norm[i], &norm[j])
            };
            if sim < NEAR_DUPLICATE {
                continue;
            }
            let cross = a.split != b.split;
            let (sev, code) = match (cross, exact) {
                (true, true) => (Severity::Error, "leak.exact_across_splits"),
                (true, false) => (Severity::Warning, "leak.near_across_splits"),
                (false, true) => (Severity::Warning, "dup.exact"),
                (false, false) => (Severity::Warning, "dup.near"),
            };
            issues.push(issue(
                sev,
                code,
                &a.id,
                format!("with {} (similarity {sim:.2})", b.id),
            ));
        }
    }
    issues
}

/// Contamination checks between splits: a scenario must live in exactly one split, and one scenario must have one gold answer.
#[must_use]
pub fn check_leakage(examples: &[Example]) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut splits: BTreeMap<&str, BTreeSet<Split>> = BTreeMap::new();
    let mut golds: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for e in examples {
        splits.entry(&e.scenario_id).or_default().insert(e.split);
        golds
            .entry(&e.scenario_id)
            .or_default()
            .insert(e.expected.to_string());
    }
    for (s, set) in &splits {
        if set.len() > 1 {
            issues.push(issue(
                Severity::Error,
                "leak.scenario_across_splits",
                "",
                format!("scenario {s} appears in {} splits", set.len()),
            ));
        }
    }
    for (s, set) in &golds {
        if set.len() > 1 {
            issues.push(issue(
                Severity::Error,
                "semantic.scenario_gold_differs",
                "",
                format!("scenario {s} has {} different gold answers", set.len()),
            ));
        }
    }
    issues
}

fn digit_run(s: &str, min: usize) -> bool {
    let (mut run, mut best) = (0usize, 0usize);
    for c in s.chars() {
        if c.is_ascii_digit() {
            run += 1;
            best = best.max(run);
        } else if c != ' ' && c != '-' && c != '.' {
            run = 0;
        }
    }
    best >= min
}

/// Personal-data scan of one text. Returns the kinds found (never the data).
#[must_use]
pub fn personal_data_kinds(text: &str) -> Vec<&'static str> {
    let mut kinds = Vec::new();
    if text
        .split_whitespace()
        .any(|w| w.contains('@') && w.rsplit('@').next().is_some_and(|d| d.contains('.')))
    {
        kinds.push("email");
    }
    if digit_run(text, 9) {
        kinds.push("phone_or_number");
    }
    if text.split_whitespace().any(|w| {
        let w: String = w.chars().filter(char::is_ascii_alphanumeric).collect();
        w.len() >= 15
            && w[..2].chars().all(|c| c.is_ascii_uppercase())
            && w[2..4].chars().all(|c| c.is_ascii_digit())
    }) {
        kinds.push("iban");
    }
    if text.split_whitespace().any(|w| {
        w.len() == 16
            && w[..6].chars().all(|c| c.is_ascii_alphabetic())
            && w[6..8].chars().all(|c| c.is_ascii_digit())
    }) {
        kinds.push("tax_code");
    }
    if text.contains("://") && text.contains('@') {
        kinds.push("url_credentials");
    }
    if crate::egress::redact(text).1 > 0 {
        kinds.push("secret");
    }
    kinds
}

fn leaves(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| leaves(x, out)),
        Value::Object(o) => o.values().for_each(|x| leaves(x, out)),
        _ => {}
    }
}

/// Privacy findings over the utterance, the context and the gold answer (string values only, never the JSON syntax).
/// A finding is an error: nothing personal enters a dataset.
#[must_use]
pub fn privacy_issues(examples: &[Example]) -> Vec<Issue> {
    let mut issues = Vec::new();
    for e in examples {
        let mut parts = vec![e.text.clone()];
        if let Some(c) = &e.context {
            leaves(c, &mut parts);
        }
        let mut gold = Vec::new();
        leaves(&e.expected, &mut gold);
        let mut kinds: BTreeSet<&'static str> =
            parts.iter().flat_map(|p| personal_data_kinds(p)).collect();
        for g in &gold {
            // Long snake_case labels (`respect_retry_after_then_policy_approved_fallback`) look like keys to the secret
            // detector; they are identifiers, so only the other personal-data kinds are checked on them.
            let label = g
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.');
            kinds.extend(
                personal_data_kinds(g)
                    .into_iter()
                    .filter(|k| !(label && *k == "secret")),
            );
        }
        for k in kinds {
            issues.push(issue(
                Severity::Error,
                "privacy.personal_data",
                &e.id,
                format!("looks like {k}"),
            ));
        }
    }
    issues
}

/// Result of importing a set of files.
#[derive(Debug, Clone, PartialEq)]
pub struct Import {
    /// Valid examples from every file.
    pub examples: Vec<Example>,
    /// Everything found.
    pub issues: Vec<Issue>,
}

impl Import {
    /// No error-level finding.
    #[must_use]
    pub fn accepted(&self) -> bool {
        !self.issues.iter().any(|i| i.severity == Severity::Error)
    }
}

/// Full import: parse each split file, then duplicates, leakage and privacy across all of them.
#[must_use]
pub fn import(files: &[(Split, &str)]) -> Import {
    let (mut examples, mut issues) = (Vec::new(), Vec::new());
    for (split, text) in files {
        let (e, i) = parse_jsonl(text, Some(*split));
        examples.extend(e);
        issues.extend(i);
    }
    let mut ids = BTreeSet::new();
    for e in &examples {
        if !ids.insert(&e.id) {
            issues.push(issue(
                Severity::Error,
                "schema.duplicate_id",
                &e.id,
                "id repeated across files",
            ));
        }
    }
    issues.extend(find_duplicates(&examples));
    issues.extend(check_leakage(&examples));
    issues.extend(privacy_issues(&examples));
    for d in DOMAINS {
        for s in [Split::Train, Split::Validation, Split::Test] {
            if !examples.iter().any(|e| e.domain == d && e.split == s) {
                issues.push(issue(
                    Severity::Warning,
                    "coverage.empty",
                    "",
                    format!("{d} has no {} examples", s.as_str()),
                ));
            }
        }
    }
    Import { examples, issues }
}

/// SHA-256 (hex) of the canonical content of a set of examples, independent of line order and whitespace.
#[must_use]
pub fn content_hash(examples: &[Example]) -> String {
    let mut lines: Vec<String> = examples
        .iter()
        .map(|e| {
            format!(
                "{}|{}|{}|{}|{}|{}|{}",
                e.id,
                e.domain,
                e.scenario_id,
                e.split.as_str(),
                e.text,
                e.context
                    .as_ref()
                    .map_or(String::new(), ToString::to_string),
                e.expected
            )
        })
        .collect();
    lines.sort();
    let mut h = Sha256::new();
    for l in &lines {
        h.update(u64::try_from(l.len()).unwrap_or(u64::MAX).to_be_bytes());
        h.update(l.as_bytes());
    }
    h.finalize().iter().fold(String::new(), |mut s, b| {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Counts per domain and split, and scenario counts.
#[must_use]
pub fn stats(examples: &[Example]) -> BTreeMap<String, BTreeMap<&'static str, (usize, usize)>> {
    let mut out: BTreeMap<String, BTreeMap<&'static str, (usize, usize)>> = BTreeMap::new();
    for d in DOMAINS {
        let m = out.entry(d.to_owned()).or_default();
        for s in [Split::Train, Split::Validation, Split::Test] {
            let rows: Vec<&Example> = examples
                .iter()
                .filter(|e| e.domain == d && e.split == s)
                .collect();
            let scenarios: BTreeSet<&str> = rows.iter().map(|e| e.scenario_id.as_str()).collect();
            m.insert(s.as_str(), (rows.len(), scenarios.len()));
        }
    }
    out
}

/// How a dataset identifier relates to the real contracts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mapping {
    /// The same thing exists in the Core under this id.
    Real(&'static str),
    /// Nothing in the Core has this id yet: the example can be scored as text/label, never executed.
    NoContract,
}

/// Dataset agent id -> real built-in agent (`orchestrator::builtin_agents`).
#[must_use]
pub fn map_agent(dataset_agent: &str) -> Mapping {
    match dataset_agent {
        "orchestrator" => Mapping::Real("orchestrator"),
        "memory" => Mapping::Real("keeper"),
        _ => Mapping::NoContract,
    }
}

/// Dataset tool id -> real tool manifest (`tool::MANIFESTS` and `device_tool::MANIFESTS`).
#[must_use]
pub fn map_tool(dataset_tool: &str) -> Mapping {
    match dataset_tool {
        "filesystem.list" => Mapping::Real("fs.list"),
        _ => Mapping::NoContract,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn row(id: &str, domain: &str, scen: &str, split: &str, text: &str, expected: &str) -> String {
        format!(
            r#"{{"id":"{id}","domain":"{domain}","scenario_id":"{scen}","split":"{split}","language":"it","source":"synthetic","input":{{"text":"{text}"}},"expected":{expected}}}"#
        )
    }

    #[test]
    fn a_valid_row_is_accepted_and_each_defect_is_named() {
        let ok = row(
            "JRV-0001",
            "intent_recognition",
            "intent_recognition-01",
            "train",
            "Apri il file",
            r#"{"intent":"file.open","agent":"scout"}"#,
        );
        let (e, i) = parse_jsonl(&ok, Some(Split::Train));
        assert_eq!((e.len(), i.len()), (1, 0));
        for (bad, code) in [
            ("{not json", "json.invalid"),
            (&ok.replace("JRV-0001", "X1"), "schema.id"),
            (&ok.replace("\"it\"", "\"en\""), "schema.language"),
            (&ok.replace("synthetic", "real"), "schema.source"),
            (
                &ok.replace("intent_recognition\"", "bogus\""),
                "schema.domain",
            ),
            (
                &ok.replace(
                    r#"{"intent":"file.open","agent":"scout"}"#,
                    r#"{"intent":"file.open"}"#,
                ),
                "semantic.expected",
            ),
            (
                &ok.replace(r#""expected":{"#, r#""extra":1,"expected":{"#),
                "schema.unknown_field",
            ),
        ] {
            let (e, i) = parse_jsonl(bad, None);
            assert!(e.is_empty(), "{code}");
            assert!(i.iter().any(|x| x.code == code), "{code}: {i:?}");
        }
        let (_, i) = parse_jsonl(&ok, Some(Split::Test));
        assert!(i.iter().any(|x| x.code == "split.mismatch"));
    }

    #[test]
    fn leakage_between_splits_is_an_error_and_never_silent() {
        let a = row(
            "JRV-0001",
            "intent_recognition",
            "intent_recognition-01",
            "train",
            "Apri il file",
            r#"{"intent":"file.open","agent":"scout"}"#,
        );
        let b = row(
            "JRV-0002",
            "intent_recognition",
            "intent_recognition-02",
            "test",
            "apri il file!",
            r#"{"intent":"file.open","agent":"scout"}"#,
        );
        let r = import(&[(Split::Train, &a), (Split::Test, &b)]);
        assert!(!r.accepted());
        assert!(
            r.issues
                .iter()
                .any(|i| i.code == "leak.exact_across_splits")
        );
        let c = row(
            "JRV-0003",
            "intent_recognition",
            "intent_recognition-01",
            "test",
            "Altro testo del tutto diverso",
            r#"{"intent":"file.open","agent":"scout"}"#,
        );
        let r = import(&[(Split::Train, &a), (Split::Test, &c)]);
        assert!(
            r.issues
                .iter()
                .any(|i| i.code == "leak.scenario_across_splits")
        );
    }

    #[test]
    fn near_duplicates_are_found_inside_a_split_and_personal_data_is_refused() {
        assert!(
            similarity(
                &normalize("Controlla la RAM in uso"),
                &normalize("controlla la ram in uso.")
            ) > 0.99
        );
        assert!(similarity("apri il file", "chiudi la finestra") < 0.4);
        let a = row(
            "JRV-0001",
            "intent_recognition",
            "intent_recognition-01",
            "train",
            "Apri il file di ieri",
            r#"{"intent":"file.open","agent":"scout"}"#,
        );
        let b = row(
            "JRV-0002",
            "intent_recognition",
            "intent_recognition-01",
            "train",
            "Apri il file di ieri sera",
            r#"{"intent":"file.open","agent":"scout"}"#,
        );
        let r = import(&[(Split::Train, &format!("{a}\n{b}"))]);
        assert!(r.issues.iter().any(|i| i.code == "dup.near"));
        let p = row(
            "JRV-0003",
            "intent_recognition",
            "intent_recognition-03",
            "train",
            "Scrivi a mario.rossi@example.com",
            r#"{"intent":"mail.send","agent":"scout"}"#,
        );
        let r = import(&[(Split::Train, &p)]);
        assert!(r.issues.iter().any(|i| i.code == "privacy.personal_data"));
        assert!(!r.accepted());
        assert_eq!(
            personal_data_kinds("chiama il 3331234567"),
            vec!["phone_or_number"]
        );
        assert!(personal_data_kinds("Il progetto si chiama EldenOS.").is_empty());
    }

    #[test]
    fn the_hash_ignores_order_and_the_identifier_maps_say_what_does_not_exist() {
        let a = row(
            "JRV-0001",
            "intent_recognition",
            "intent_recognition-01",
            "train",
            "uno",
            r#"{"intent":"a","agent":"b"}"#,
        );
        let b = row(
            "JRV-0002",
            "intent_recognition",
            "intent_recognition-02",
            "train",
            "due",
            r#"{"intent":"a","agent":"b"}"#,
        );
        let x = parse_jsonl(&format!("{a}\n{b}"), None).0;
        let y = parse_jsonl(&format!("{b}\n{a}"), None).0;
        assert_eq!(content_hash(&x), content_hash(&y));
        assert_eq!(map_agent("memory"), Mapping::Real("keeper"));
        assert_eq!(map_agent("analytics"), Mapping::NoContract);
        assert_eq!(map_tool("filesystem.list"), Mapping::Real("fs.list"));
        assert_eq!(map_tool("git.status"), Mapping::NoContract);
        assert!(crate::tool::manifest("fs.list").is_some());
    }
}
