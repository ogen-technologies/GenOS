//! Non-blocking service-owned boundaries. There is no production backend here.
use crate::{
    Domain, Error, Model, Outcome, Result, Role, Scope, Stamp, TaskId, Words, context,
    tools::{Permit, ToolRequest},
};
use alloc::boxed::Box;
use gen_system::assistant::{Isolation, Requirements, WorkLease};

pub struct Dependency {
    pub task: TaskId,
    pub summary: Words<512>,
}
pub struct Generation<'a> {
    pub policy: &'static str,
    pub stamp: Stamp,
    pub model: Model,
    pub role: Role,
    pub domain: Domain,
    pub purpose: crate::Purpose,
    /// True only for a question or after a real committed backend receipt has
    /// reached this task/ancestor. A narrative or read/navigation is not proof.
    pub may_finish: bool,
    pub goal: &'a str,
    pub context: context::View<'a>,
    pub dependencies: &'a [Dependency],
    pub next_task: u8,
    pub generations_remaining: u8,
    pub tools_remaining: u8,
}
impl Generation<'_> {
    pub fn tools(&self) -> impl Iterator<Item = &'static crate::tools::Descriptor> {
        crate::tools::catalogue(self.role, self.domain)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InferenceId(pub u64);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InferencePoll {
    Pending,
    Complete { stamp: Stamp, bytes: usize },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cancellation {
    Complete,
    Pending,
    Indeterminate,
}
/// The real adapter must execute CPU work only within the supplied single-use
/// lease, with independent EL0 preemption or cancellable accelerator admission.
/// submit/poll are bounded quanta, not a blocking generation or cooperative Rust
/// callback pretending to isolate a model. Pending work wakes its actual owner.
pub trait Inference {
    fn loaded_model(&self) -> Option<Model>;
    fn requirements(&self) -> Requirements;
    fn isolation(&self) -> Isolation;
    fn cpu_time_us(&self) -> u64;
    fn submit(&mut self, generation: &Generation<'_>, lease: WorkLease) -> Result<InferenceId>;
    fn poll(
        &mut self,
        id: InferenceId,
        lease: WorkLease,
        output: &mut [u8],
    ) -> Result<InferencePoll>;
    /// Bounded cancellation admission; Pending is never treated as quiescence.
    fn cancel(&mut self, id: InferenceId) -> Result<Cancellation>;
    fn poll_cancel(&mut self, id: InferenceId) -> Result<Cancellation>;
    fn suspend(&mut self, id: InferenceId) -> Result<()>;
    fn next_deadline_ms(&self) -> Option<u64> {
        None
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ToolId(pub u64);
pub struct ToolReceipt {
    pub stamp: Stamp,
    pub outcome: Outcome,
    /// Trusted adapter supplies a new project/context revision after a real
    /// committed change. Orchestration pauses for an explicitly refreshed view.
    pub changed: Option<Scope>,
    pub summary: Words<384>,
}
pub enum ToolPoll {
    Pending,
    Complete(Box<ToolReceipt>),
}
/// Preserve Runtime principal, permissions, current epoch and per-invocation
/// action confirmation. Permit proves orchestration review only, not OS rights.
/// Unknown mutation outcomes require explicit reconciliation, never auto-retry.
pub trait ToolBroker {
    fn submit(&mut self, request: ToolRequest<'_>, permit: Permit) -> Result<ToolId>;
    fn poll(&mut self, id: ToolId) -> Result<ToolPoll>;
    fn cancel(&mut self, id: ToolId) -> Result<Cancellation>;
    fn poll_cancel(&mut self, id: ToolId) -> Result<Cancellation>;
    fn next_deadline_ms(&self) -> Option<u64> {
        None
    }
}
pub(crate) fn system_error(error: Error) -> gen_system::Error {
    match error {
        Error::Capacity => gen_system::Error::Capacity,
        Error::Busy => gen_system::Error::Busy,
        Error::Unavailable | Error::Backend | Error::Isolation => gen_system::Error::Unavailable,
        Error::Invalid => gen_system::Error::Invalid,
        _ => gen_system::Error::Denied,
    }
}
