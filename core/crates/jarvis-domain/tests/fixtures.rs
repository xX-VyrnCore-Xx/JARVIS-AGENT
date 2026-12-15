//! Runs the shared cross-platform contract fixtures against the Rust domain rules
//! (REQ-TEC-002, AT-COM-002). The same files are consumed by Python and .NET.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use jarvis_contracts::v1::{CommandEnvelope, DataClassification, EventEnvelope};
use jarvis_domain::{Clock, validate_command, validate_event};
use prost_types::Timestamp;
use serde_json::Value;

struct FixedClock(DateTime<Utc>);
impl Clock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        self.0
    }
}

fn fixture(name: &str) -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../contracts/fixtures")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&p).expect("read fixture"))
        .expect("parse fixture")
}

fn ts(v: &Value) -> Option<Timestamp> {
    v.as_str().map(|s| {
        let t = DateTime::parse_from_rfc3339(s)
            .expect("rfc3339")
            .with_timezone(&Utc);
        Timestamp {
            seconds: t.timestamp(),
            nanos: i32::try_from(t.timestamp_subsec_nanos()).unwrap(),
        }
    })
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap().to_owned()
}

#[test]
fn command_cases() {
    let f = fixture("command_envelope.cases.json");
    let now = DateTime::parse_from_rfc3339(f["now"].as_str().unwrap())
        .unwrap()
        .with_timezone(&Utc);
    let clock = FixedClock(now);
    let cases = f["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let e = &c["envelope"];
        let cmd = CommandEnvelope {
            command_id: s(e, "command_id"),
            principal_id: s(e, "principal_id"),
            correlation_id: s(e, "correlation_id"),
            schema_version: u32::try_from(e["schema_version"].as_u64().unwrap()).unwrap(),
            expected_revision: e["expected_revision"].as_u64().unwrap(),
            deadline: ts(&e["deadline"]),
            command_type: s(e, "command_type"),
            payload: vec![0u8; usize::try_from(e["payload_len"].as_u64().unwrap()).unwrap()],
        };
        let name = c["name"].as_str().unwrap();
        match (validate_command(&cmd, &clock), c["expect"]["ok"].as_bool()) {
            (Ok(()), Some(true)) => {}
            (Err(err), None) => {
                assert_eq!(
                    err.class.as_str_name(),
                    c["expect"]["error_class"].as_str().unwrap(),
                    "{name}"
                );
                assert_eq!(err.code, c["expect"]["code"].as_str().unwrap(), "{name}");
            }
            (got, _) => panic!("case {name}: unexpected result {got:?}"),
        }
    }
}

#[test]
fn event_cases() {
    let f = fixture("event_envelope.cases.json");
    let cases = f["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let e = &c["envelope"];
        let class =
            DataClassification::from_str_name(e["classification"].as_str().unwrap()).unwrap();
        let ev = EventEnvelope {
            event_id: s(e, "event_id"),
            aggregate_id: s(e, "aggregate_id"),
            sequence: e["sequence"].as_u64().unwrap(),
            timestamp: ts(&e["timestamp"]),
            causation_id: s(e, "causation_id"),
            classification: class as i32,
            schema_version: u32::try_from(e["schema_version"].as_u64().unwrap()).unwrap(),
            event_type: s(e, "event_type"),
            payload: vec![0u8; usize::try_from(e["payload_len"].as_u64().unwrap()).unwrap()],
        };
        let name = c["name"].as_str().unwrap();
        match (validate_event(&ev), c["expect"]["ok"].as_bool()) {
            (Ok(()), Some(true)) => {}
            (Err(err), None) => {
                assert_eq!(
                    err.class.as_str_name(),
                    c["expect"]["error_class"].as_str().unwrap(),
                    "{name}"
                );
                assert_eq!(err.code, c["expect"]["code"].as_str().unwrap(), "{name}");
            }
            (got, _) => panic!("case {name}: unexpected result {got:?}"),
        }
    }
}
