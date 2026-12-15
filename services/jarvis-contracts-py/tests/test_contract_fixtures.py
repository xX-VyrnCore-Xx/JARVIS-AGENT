"""Python consumes the shared contract fixtures (REQ-TEC-002).

Validation rules are Rust-owned; here we prove that the generated Python bindings
round-trip every fixture envelope byte-exactly and preserve every field.
"""

from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

import pytest
from google.protobuf.timestamp_pb2 import Timestamp
from jarvis_contracts import load

FIXTURES = Path(__file__).resolve().parents[3] / "contracts" / "fixtures"


def _ts(value: str | None) -> Timestamp | None:
    if value is None:
        return None
    ts = Timestamp()
    ts.FromDatetime(datetime.fromisoformat(value.replace("Z", "+00:00")).astimezone(UTC))
    return ts


def _cases(name: str) -> list[dict]:
    data = json.loads((FIXTURES / name).read_text(encoding="utf-8"))
    assert data["cases"], "fixture must not be empty"
    return data["cases"]


@pytest.fixture(scope="module")
def bindings():
    return load()


@pytest.mark.parametrize("case", _cases("command_envelope.cases.json"), ids=lambda c: c["name"])
def test_command_roundtrip(bindings, case):
    common, _ = bindings
    e = case["envelope"]
    msg = common.CommandEnvelope(
        command_id=e["command_id"],
        principal_id=e["principal_id"],
        correlation_id=e["correlation_id"],
        schema_version=e["schema_version"],
        expected_revision=e["expected_revision"],
        command_type=e["command_type"],
        payload=bytes(e["payload_len"]),
    )
    deadline = _ts(e["deadline"])
    if deadline is not None:
        msg.deadline.CopyFrom(deadline)
    parsed = common.CommandEnvelope.FromString(msg.SerializeToString(deterministic=True))
    assert parsed == msg
    assert parsed.HasField("deadline") == (e["deadline"] is not None)
    assert len(parsed.payload) == e["payload_len"]


@pytest.mark.parametrize("case", _cases("event_envelope.cases.json"), ids=lambda c: c["name"])
def test_event_roundtrip(bindings, case):
    common, _ = bindings
    e = case["envelope"]
    msg = common.EventEnvelope(
        event_id=e["event_id"],
        aggregate_id=e["aggregate_id"],
        sequence=e["sequence"],
        causation_id=e["causation_id"],
        classification=common.DataClassification.Value(e["classification"]),
        schema_version=e["schema_version"],
        event_type=e["event_type"],
        payload=bytes(e["payload_len"]),
    )
    timestamp = _ts(e["timestamp"])
    if timestamp is not None:
        msg.timestamp.CopyFrom(timestamp)
    parsed = common.EventEnvelope.FromString(msg.SerializeToString(deterministic=True))
    assert parsed == msg
    assert parsed.HasField("timestamp") == (e["timestamp"] is not None)


def test_error_classes_match_spec(bindings):
    """REQ-COM-005: exactly the nine specified classes plus UNSPECIFIED."""
    common, _ = bindings
    names = {v.name for v in common.DESCRIPTOR.enum_types_by_name["ErrorClass"].values}
    assert names == {
        "ERROR_CLASS_UNSPECIFIED",
        "ERROR_CLASS_INVALID_ARGUMENT",
        "ERROR_CLASS_UNAUTHENTICATED",
        "ERROR_CLASS_PERMISSION_DENIED",
        "ERROR_CLASS_CONFLICT",
        "ERROR_CLASS_RESOURCE_EXHAUSTED",
        "ERROR_CLASS_UNAVAILABLE",
        "ERROR_CLASS_DEADLINE_EXCEEDED",
        "ERROR_CLASS_INTERNAL",
        "ERROR_CLASS_UNKNOWN_EFFECT",
    }


def test_runtime_phases_match_spec(bindings):
    """REQ-RUN-001: the eight specified phases."""
    _, health = bindings
    names = {v.name for v in health.DESCRIPTOR.enum_types_by_name["RuntimePhase"].values}
    assert names == {
        "RUNTIME_PHASE_UNSPECIFIED",
        "RUNTIME_PHASE_INITIALIZING",
        "RUNTIME_PHASE_READY",
        "RUNTIME_PHASE_SAFE_MODE",
        "RUNTIME_PHASE_MAINTENANCE",
        "RUNTIME_PHASE_RECOVERING",
        "RUNTIME_PHASE_SUSPENDED",
        "RUNTIME_PHASE_SHUTTING_DOWN",
        "RUNTIME_PHASE_STOPPED",
    }
