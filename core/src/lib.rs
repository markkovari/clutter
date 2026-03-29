//! Shared types for the Clutter multi-agent orchestration system.
//!
//! This crate defines the serialisation contract between the agent-runner
//! (which writes `state.json`) and the control-plane (which reads it).

mod state;

pub use state::{AgentState, AgentStatus, StepResult, StepStatus};
