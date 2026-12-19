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
pub mod news;
pub mod pg_local;
pub mod proactive;
pub mod remote;
mod security_svc;
mod service;
mod settings_svc;
mod stream;
pub mod sync_svc;
mod system;
pub mod telegram;
/// Mutually authenticated TLS with pinning; the code lives in `jarvis-tls` so clients can share it without the Core.
pub use jarvis_tls as tls;
pub mod github;
pub mod tool_cap;
mod tools;
pub mod weather;
pub mod websearch;
pub mod wiki;
mod worker;

pub use daemon::{Daemon, InferenceInfo, ServeError};
