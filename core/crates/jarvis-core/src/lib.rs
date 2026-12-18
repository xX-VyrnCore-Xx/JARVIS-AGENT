//! The JARVIS Core daemon (REQ-CORE-001, REQ-RUN-001/002, REQ-SEC-001, REQ-DEP-002).
//!
//! Slice 2 scope: gRPC over a Unix-domain socket only (no TCP listener exists), peer-credential
//! authentication of the local owner, health, and a default-deny `Execute`. Device pairing, tokens,
//! audit chain, event streams and recovery are NOT implemented yet.

mod agent_svc;
mod automation_svc;
pub mod backup;
pub mod cognition;
mod connector_svc;
mod conversation;
mod daemon;
mod device_tool_svc;
pub mod egress;
mod eval_svc;
pub mod gate;
mod goal_exec;
pub mod http;
pub mod inference;
pub mod kek;
mod memory;
mod memory_embed;
pub mod proactive;
pub mod remote;
mod security_svc;
mod service;
mod stream;
mod system;
pub mod telegram;
pub mod tls;
pub mod tool_cap;
mod tools;
mod worker;

pub use daemon::{Daemon, InferenceInfo, ServeError};
