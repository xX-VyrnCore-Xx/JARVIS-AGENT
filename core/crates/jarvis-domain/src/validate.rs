use jarvis_contracts::v1::{CommandEnvelope, DataClassification, ErrorClass, EventEnvelope};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Clock, DomainError};

/// The only schema version of `jarvis.v1` envelopes.
pub const SUPPORTED_SCHEMA_VERSION: u32 = 1;
/// Upper bound on envelope payload size (bounded queues and buffers, REQ-ARC-005).
pub const MAX_PAYLOAD_BYTES: usize = 1024 * 1024;

fn is_uuid(s: &str) -> bool {
    Uuid::try_parse(s).is_ok()
}

/// Validates a command envelope before any side effect (REQ-COM-002, AT-COM-002).
///
/// Checks run in a fixed order; the first failure is returned.
pub fn validate_command(cmd: &CommandEnvelope, clock: &dyn Clock) -> Result<(), DomainError> {
    if !is_uuid(&cmd.command_id) {
        return Err(DomainError::invalid(
            "command.invalid_command_id",
            "command_id must be a UUID",
        ));
    }
    if cmd.principal_id.is_empty() {
        return Err(DomainError::invalid(
            "command.missing_principal",
            "principal_id is required",
        ));
    }
    if !is_uuid(&cmd.correlation_id) {
        return Err(DomainError::invalid(
            "command.invalid_correlation_id",
            "correlation_id must be a UUID",
        ));
    }
    if cmd.schema_version != SUPPORTED_SCHEMA_VERSION {
        return Err(DomainError::invalid(
            "command.unsupported_schema_version",
            "schema_version is not supported",
        ));
    }
    if !cmd.aggregate_id.is_empty() && !is_uuid(&cmd.aggregate_id) {
        return Err(DomainError::invalid(
            "command.invalid_aggregate_id",
            "aggregate_id must be a UUID when present",
        ));
    }
    if cmd.command_type.is_empty() {
        return Err(DomainError::invalid(
            "command.missing_type",
            "command_type is required",
        ));
    }
    if cmd.payload.len() > MAX_PAYLOAD_BYTES {
        return Err(DomainError {
            class: ErrorClass::ResourceExhausted,
            code: "command.payload_too_large",
            message: "payload exceeds the maximum size",
            retryable: false,
        });
    }
    let Some(deadline) = cmd.deadline.as_ref() else {
        return Err(DomainError::invalid(
            "command.missing_deadline",
            "deadline is required",
        ));
    };
    let deadline = u32::try_from(deadline.nanos)
        .ok()
        .filter(|n| *n < 1_000_000_000)
        .and_then(|n| {
            OffsetDateTime::from_unix_timestamp(deadline.seconds)
                .ok()
                .and_then(|t| t.checked_add(time::Duration::nanoseconds(i64::from(n))))
        })
        .ok_or_else(|| {
            DomainError::invalid(
                "command.invalid_deadline",
                "deadline is not a valid timestamp",
            )
        })?;
    if deadline <= clock.now() {
        return Err(DomainError {
            class: ErrorClass::DeadlineExceeded,
            code: "command.deadline_exceeded",
            message: "deadline has already passed",
            retryable: false,
        });
    }
    Ok(())
}

/// Validates an event envelope (REQ-COM-002).
pub fn validate_event(ev: &EventEnvelope) -> Result<(), DomainError> {
    if !is_uuid(&ev.event_id) {
        return Err(DomainError::invalid(
            "event.invalid_event_id",
            "event_id must be a UUID",
        ));
    }
    if !is_uuid(&ev.aggregate_id) {
        return Err(DomainError::invalid(
            "event.invalid_aggregate_id",
            "aggregate_id must be a UUID",
        ));
    }
    if ev.sequence == 0 {
        return Err(DomainError::invalid(
            "event.invalid_sequence",
            "sequence starts at 1",
        ));
    }
    if !is_uuid(&ev.causation_id) {
        return Err(DomainError::invalid(
            "event.invalid_causation_id",
            "causation_id must be a UUID",
        ));
    }
    if ev.schema_version != SUPPORTED_SCHEMA_VERSION {
        return Err(DomainError::invalid(
            "event.unsupported_schema_version",
            "schema_version is not supported",
        ));
    }
    if ev.timestamp.is_none() {
        return Err(DomainError::invalid(
            "event.missing_timestamp",
            "timestamp is required",
        ));
    }
    if ev.classification == DataClassification::Unspecified as i32 {
        return Err(DomainError::invalid(
            "event.missing_classification",
            "classification is required",
        ));
    }
    if ev.event_type.is_empty() {
        return Err(DomainError::invalid(
            "event.missing_type",
            "event_type is required",
        ));
    }
    if ev.payload.len() > MAX_PAYLOAD_BYTES {
        return Err(DomainError {
            class: ErrorClass::ResourceExhausted,
            code: "event.payload_too_large",
            message: "payload exceeds the maximum size",
            retryable: false,
        });
    }
    Ok(())
}
