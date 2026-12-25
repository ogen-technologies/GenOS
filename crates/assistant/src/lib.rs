//! Bounded local orchestration. Model output is data, never execution authority.
//! A single genuinely admitted inference owner serves all logical specialists.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;

pub mod context;
pub mod model;
pub mod output;
pub mod ports;
pub mod prompt;
pub mod review;
pub mod schema;
pub mod tools;
mod workflow;

pub use gen_system::assistant::intent::Purpose;
pub use model::*;
pub use workflow::Orchestrator;

pub const TASKS: usize = 16;
pub const DEPTH: usize = 4;
pub const GENERATIONS: usize = 6;
pub const TOOLS: usize = 32;
pub const TOOL_BATCH: usize = 8;
pub const EVENTS: usize = 64;
pub const OUTPUT_BYTES: usize = 16 * 1024;
pub const CONTEXT_FACTS: usize = 16;
pub const CONTEXT_BYTES: usize = 8 * 1024;
pub const GENERATION_TIMEOUT_MS: u64 = 60_000;
pub const RUN_TIMEOUT_MS: u64 = 300_000;
pub const CANCEL_TIMEOUT_MS: u64 = 10_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Capacity,
    Busy,
    Unavailable,
    Denied,
    Stale,
    Timeout,
    Cancelled,
    Indeterminate,
    Backend,
    Isolation,
    Clock,
}
pub type Result<T> = core::result::Result<T, Error>;
