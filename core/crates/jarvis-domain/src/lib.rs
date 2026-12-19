//! Pure domain rules for the JARVIS Core (REQ-CORE-003, REQ-ARC-004).
//!
//! No network, UI or provider SDK dependencies are permitted in this crate;
//! `scripts/check_architecture.py` enforces that (AT-ARC-001).

pub mod agent;
pub mod autonomy;
mod capability;
mod clock;
pub mod context;
pub mod dataset;
pub mod device_tool;
mod egress;
mod error;
pub mod extension;
pub mod github;
pub mod graph;
pub mod identity;
pub mod inference;
pub mod intent;
pub mod mail;
pub mod memory;
pub mod news;
pub mod nlu;
pub mod oauth;
pub mod orchestrator;
pub mod parse;
pub mod plan;
mod policy;
mod ports;
pub mod proactive;
pub mod profile;
pub mod proposal;
pub mod queue;
pub mod reason;
pub mod reference;
pub mod retry;
mod runtime;
pub mod skill;
pub mod style;
pub mod tool;
mod validate;
pub mod weather;
pub mod websearch;
pub mod wiki;

pub use capability::Scope;
pub use clock::{Clock, SystemClock};
pub use egress::{ConnectorPolicy, DataClass, DenyReason, Verdict, decide, redact, scan_secrets};
pub use error::DomainError;
pub use policy::{Decision, Effect, evaluate};
pub use ports::{
    Authorizer, BoxFut, EventPublisher, InferencePort, MemoryPort, PortError, Ports, ToolPort,
};
pub use runtime::RuntimeStatus;
pub use validate::{MAX_PAYLOAD_BYTES, SUPPORTED_SCHEMA_VERSION, validate_command, validate_event};
