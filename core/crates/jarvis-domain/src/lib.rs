//! Pure domain rules for the JARVIS Core (REQ-CORE-003, REQ-ARC-004).
//!
//! No network, UI or provider SDK dependencies are permitted in this crate;
//! `scripts/check_architecture.py` enforces that (AT-ARC-001).

mod capability;
mod clock;
mod error;
mod policy;
mod runtime;
mod validate;

pub use capability::Scope;
pub use clock::{Clock, SystemClock};
pub use error::DomainError;
pub use policy::{Decision, Effect, evaluate};
pub use runtime::RuntimeStatus;
pub use validate::{MAX_PAYLOAD_BYTES, SUPPORTED_SCHEMA_VERSION, validate_command, validate_event};
