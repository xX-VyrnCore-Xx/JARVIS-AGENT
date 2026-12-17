//! Dataset registry: immutable, versioned, hash-checked imports with lineage (REQ-EVAL-001).
//!
//! `registry.json` lists every imported version; the files live under `<name>/<version>/`. A version is never
//! rewritten: changing data means importing a new version that names its parent.

use std::collections::BTreeSet;
use std::path::Path;

use jarvis_domain::dataset::{self, Example, Severity, Split};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const FILES: [(Split, &str); 3] = [
    (Split::Train, "train.jsonl"),
    (Split::Validation, "validation.jsonl"),
    (Split::Test, "test.jsonl"),
];

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn read_registry(root: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(root.join("registry.json")) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("registry.json: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Ok(json!({"schema": 1, "datasets": []}))
        }
        Err(e) => Err(format!("registry.json: {e}")),
    }
}

fn valid_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
}

/// Imports `src` (`train.jsonl`, `validation.jsonl`, `test.jsonl`) as `name`@`version`. Refuses any error-level finding, an existing
/// version, or an unknown parent. Returns the registry entry.
pub fn import_dataset(
    root: &Path,
    src: &Path,
    name: &str,
    version: &str,
    parent: Option<&str>,
) -> Result<Value, String> {
    if !valid_token(name) || !valid_token(version) {
        return Err("name and version may only contain letters, digits, `-`, `_` and `.`".into());
    }
    let mut reg = read_registry(root)?;
    let list = reg["datasets"].as_array().cloned().unwrap_or_default();
    if list
        .iter()
        .any(|d| d["name"] == name && d["version"] == version)
    {
        return Err(format!(
            "{name}@{version} is already registered: versions are immutable, import a new one"
        ));
    }
    if let Some(p) = parent
        && !list.iter().any(|d| d["name"] == name && d["version"] == p)
    {
        return Err(format!("parent {name}@{p} is not registered"));
    }
    let mut texts = Vec::new();
    for (split, file) in FILES {
        texts.push((
            split,
            file,
            std::fs::read_to_string(src.join(file)).map_err(|e| format!("{file}: {e}"))?,
        ));
    }
    let imp = dataset::import(
        &texts
            .iter()
            .map(|(s, _, t)| (*s, t.as_str()))
            .collect::<Vec<_>>(),
    );
    let (errors, warnings): (Vec<_>, Vec<_>) = imp
        .issues
        .iter()
        .partition(|i| i.severity == Severity::Error);
    if !errors.is_empty() {
        let first: Vec<String> = errors
            .iter()
            .take(5)
            .map(|i| format!("{} {} {}", i.code, i.id, i.detail))
            .collect();
        return Err(format!(
            "{} error(s), import refused: {}",
            errors.len(),
            first.join("; ")
        ));
    }
    let dest = root.join(name).join(version);
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    for (split, file, text) in &texts {
        std::fs::write(dest.join(file), text).map_err(|e| e.to_string())?;
        let rows: Vec<&Example> = imp.examples.iter().filter(|e| e.split == *split).collect();
        let scenarios: BTreeSet<&str> = rows.iter().map(|e| e.scenario_id.as_str()).collect();
        files.push(json!({"split": split.as_str(), "file": file, "sha256": hex(&Sha256::digest(text.as_bytes())), "examples": rows.len(), "scenarios": scenarios.len()}));
    }
    let mut unmapped_agents = BTreeSet::new();
    let mut unmapped_tools = BTreeSet::new();
    for e in &imp.examples {
        let mut agents: Vec<&str> = Vec::new();
        for k in ["agent", "primary"] {
            agents.extend(e.expected.get(k).and_then(Value::as_str));
        }
        for k in ["secondary", "agents"] {
            agents.extend(
                e.expected
                    .get(k)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str),
            );
        }
        for a in agents {
            if dataset::map_agent(a) == dataset::Mapping::NoContract {
                unmapped_agents.insert(a.to_owned());
            }
        }
        if let Some(t) = e.expected.get("tool").and_then(Value::as_str)
            && dataset::map_tool(t) == dataset::Mapping::NoContract
        {
            unmapped_tools.insert(t.to_owned());
        }
    }
    let entry = json!({
        "name": name, "version": version, "parent": parent, "language": "it", "source": "synthetic",
        "content_hash": dataset::content_hash(&imp.examples),
        "examples": imp.examples.len(),
        "files": files,
        "findings": {"errors": 0, "warnings": warnings.len(), "warning_codes": warnings.iter().map(|i| i.code).collect::<BTreeSet<_>>()},
        "id_mapping": {
            "agents_without_core_contract": unmapped_agents,
            "tools_without_core_contract": unmapped_tools,
            "note": "identifiers without a Core contract are scored as labels and can never be executed",
        },
    });
    reg["datasets"]
        .as_array_mut()
        .ok_or("registry.json is malformed")?
        .push(entry.clone());
    std::fs::write(
        root.join("registry.json"),
        serde_json::to_string_pretty(&reg).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(entry)
}

/// Loads a registered dataset after checking every file against its recorded hash. `version` of `None` means the newest.
pub fn load_dataset(
    root: &Path,
    name: &str,
    version: Option<&str>,
) -> Result<(Vec<Example>, Value), String> {
    let reg = read_registry(root)?;
    let entry = reg["datasets"]
        .as_array()
        .into_iter()
        .flatten()
        .rfind(|d| d["name"] == name && version.is_none_or(|v| d["version"] == v))
        .ok_or_else(|| format!("{name} is not registered"))?
        .clone();
    let v = entry["version"].as_str().unwrap_or_default();
    let mut all = Vec::new();
    for f in entry["files"].as_array().into_iter().flatten() {
        let file = f["file"].as_str().unwrap_or_default();
        let text = std::fs::read_to_string(root.join(name).join(v).join(file))
            .map_err(|e| format!("{file}: {e}"))?;
        if f["sha256"].as_str() != Some(hex(&Sha256::digest(text.as_bytes())).as_str()) {
            return Err(format!(
                "{name}@{v}/{file}: sha256 differs from the registry (the dataset was modified)"
            ));
        }
        let split =
            Split::parse(f["split"].as_str().unwrap_or_default()).ok_or("bad split in registry")?;
        let (e, issues) = dataset::parse_jsonl(&text, Some(split));
        if issues.iter().any(|i| i.severity == Severity::Error) {
            return Err(format!("{file}: registered data no longer validates"));
        }
        all.extend(e);
    }
    if entry["content_hash"].as_str() != Some(dataset::content_hash(&all).as_str()) {
        return Err(format!(
            "{name}@{v}: content hash differs from the registry"
        ));
    }
    Ok((all, entry))
}
