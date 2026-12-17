//! The registered JARVIS Mixed dataset: immutability, tamper detection, the test split staying sealed, and determinism.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use jarvis_eval::{bench, registry};

fn registry_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../eval/registry")
}

fn copy_registry() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let src = registry_root();
    for rel in [
        "registry.json",
        "jarvis-mixed/1.0.0/train.jsonl",
        "jarvis-mixed/1.0.0/validation.jsonl",
        "jarvis-mixed/1.0.0/test.jsonl",
    ] {
        let to = dir.path().join(rel);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(src.join(rel), to).unwrap();
    }
    dir
}

#[test]
fn registered_dataset_loads_with_verified_hashes() {
    let (examples, entry) = registry::load_dataset(&registry_root(), "jarvis-mixed", None).unwrap();
    assert_eq!(examples.len(), 500);
    assert_eq!(entry["version"], "1.0.0");
}

#[test]
fn a_changed_byte_is_detected() {
    let dir = copy_registry();
    let f = dir.path().join("jarvis-mixed/1.0.0/validation.jsonl");
    let mut text = std::fs::read_to_string(&f).unwrap();
    text.push('\n');
    text.push(' ');
    std::fs::write(&f, text).unwrap();
    assert!(registry::load_dataset(dir.path(), "jarvis-mixed", None).is_err());
}

#[test]
fn versions_are_immutable() {
    let dir = copy_registry();
    let src = dir.path().join("jarvis-mixed/1.0.0");
    let err =
        registry::import_dataset(dir.path(), &src, "jarvis-mixed", "1.0.0", None).unwrap_err();
    assert!(err.contains("already registered"), "{err}");
}

#[test]
fn test_split_is_scored_only_with_final() {
    let (examples, entry) = registry::load_dataset(&registry_root(), "jarvis-mixed", None).unwrap();
    let sealed = bench::run(&examples, &entry, false).unwrap();
    assert!(
        !sealed.to_string().contains("\"test\""),
        "test results leaked without --final"
    );
    let a = bench::run(&examples, &entry, true).unwrap();
    let b = bench::run(&examples, &entry, true).unwrap();
    assert_eq!(
        a["results_sha256"], b["results_sha256"],
        "benchmark is not deterministic"
    );
}

#[test]
fn a_regression_is_reported() {
    let (examples, entry) = registry::load_dataset(&registry_root(), "jarvis-mixed", None).unwrap();
    let now = bench::run(&examples, &entry, false).unwrap();
    assert!(bench::regressions(&now, &now, "validation").is_empty());
    let mut worse = now.clone();
    worse["splits"]["validation"]["voice_interaction"]["rules"]["accuracy"] =
        serde_json::json!(0.0);
    let found = bench::regressions(&now, &worse, "validation");
    assert!(
        found
            .iter()
            .any(|r| r["domain"] == "voice_interaction" && r["predictor"] == "rules"),
        "{found:?}"
    );
    assert!(
        bench::regressions(&worse, &now, "validation").is_empty(),
        "an improvement is not a regression"
    );
}
