use jarvis_contracts::v1::{Error, ErrorClass};

/// Typed domain error with a stable machine code (REQ-COM-005).
///
/// Messages are static and redacted by construction: no caller input is echoed back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {message}")]
pub struct DomainError {
    /// Standard error class.
    pub class: ErrorClass,
    /// Stable machine code, e.g. `command.invalid_command_id`.
    pub code: &'static str,
    /// Short, static, client-safe message.
    pub message: &'static str,
    /// Whether the caller may retry unchanged.
    pub retryable: bool,
}

impl DomainError {
    pub(crate) const fn invalid(code: &'static str, message: &'static str) -> Self {
        Self {
            class: ErrorClass::InvalidArgument,
            code,
            message,
            retryable: false,
        }
    }
}

impl From<DomainError> for Error {
    fn from(e: DomainError) -> Self {
        Error {
            error_class: e.class as i32,
            code: e.code.to_owned(),
            message: e.message.to_owned(),
            retryable: e.retryable,
        }
    }
}
