//! Policy engine for NisDive.
//!
//! This crate has no network stack and no process-spawning API. The desktop
//! shell is not allowed to execute input itself. It can only ask this engine,
//! which is what the `nisdive-policyd` process links.

#![forbid(unsafe_code)]

mod audit;
mod clock;
mod engine;
mod error;
mod executor;
mod mock_desktop;
mod probe;
mod redaction;
mod risk;
mod store;

pub use audit::{AuditSink, FileAudit};
pub use clock::{Clock, ManualClock, SystemClock};
pub use engine::{
    parts_with_defaults, Engine, EngineParts, ScriptedTokens, SystemTokens, TokenSource,
};
pub use error::PolicyError;
pub use executor::{DeferredExecutor, ExecutionGrant, Executor, RecordingExecutor};
pub use mock_desktop::{MockDesktop, MockEffect};
pub use probe::{ForegroundProbe, LiveWindow, NoProbe, ProbeRead, ScriptedProbe};
pub use redaction::{
    CaptureVerdict, CapturedFrame, DefaultRedactionHook, RedactionHook, RedactionOutcome,
};
pub use store::ExtraRule;

pub use nisdive_schema::*;
