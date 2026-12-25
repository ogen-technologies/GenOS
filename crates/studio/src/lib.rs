//! Native application authoring. Documents are data, never Rust/JS/shader code.
//! Editing and compilation run outside rendering; projections only borrow them.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;

pub mod codec;
pub mod compile;
pub use compile::Program;
pub mod edit;
pub mod expression;
pub mod factory;
pub mod model;
pub mod validate;
pub mod value;

pub use edit::{Command, Workspace};
pub use model::*;
pub use value::Value;

pub const DOCUMENT_BYTES: usize = 1024 * 1024;
pub const NODE_LIMIT: usize = 1024;
pub const PAGE_LIMIT: usize = 32;
pub const DEPTH_LIMIT: usize = 16;
pub const PROVIDER_LIMIT: usize = 16;
pub const CONNECTION_LIMIT: usize = 32;
pub const REQUEST_LIMIT: usize = 128;
pub const MEMORY_LIMIT: usize = 256;
pub const CONTROLLER_LIMIT: usize = 128;
pub const STEP_LIMIT: usize = 1024;
pub const PATCH_LIMIT: usize = 128;
pub const HISTORY_ENTRIES: usize = 50;
pub const HISTORY_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Capacity,
    Missing(Id),
    Duplicate(Id),
    Cycle(Id),
    Type,
    Stale,
    Denied,
    Busy,
    Unsupported,
    Arithmetic,
}
pub type Result<T> = core::result::Result<T, Error>;
