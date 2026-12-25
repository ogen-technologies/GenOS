use crate::{Error, Result, tools::ToolKind};
use gen_app_contract::{Text, authoring::ports::ProjectRevision};

/// Only the reviewed local artefact family. No URL or remote provider is accepted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Model {
    Qwen35TwoBillionQ4Km,
    Qwen35SmallQ4Km,
}
impl Model {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Qwen35TwoBillionQ4Km => "Qwen3.5-2B GGUF Q4_K_M",
            Self::Qwen35SmallQ4Km => "Qwen3.5-0.8B GGUF Q4_K_M",
        }
    }
    pub const fn license(self) -> &'static str {
        "Apache-2.0"
    }
    /// Planning estimate, never a memory admission or proof of a loaded model.
    pub const fn estimated_file_bytes(self) -> u64 {
        match self {
            Self::Qwen35TwoBillionQ4Km => 1_270_808_032,
            Self::Qwen35SmallQ4Km => 527_502_816,
        }
    }
    /// A pinned artefact is still not proof of loading or runtime qualification.
    pub const fn expected_sha256(self) -> Option<[u8; 32]> {
        match self {
            Self::Qwen35TwoBillionQ4Km => Some([
                0x0b, 0xfe, 0x35, 0xaf, 0xc9, 0xf0, 0x5b, 0x7f, 0xac, 0x3f, 0xa0, 0x49, 0x25, 0xe0,
                0x51, 0xac, 0x79, 0x39, 0xa4, 0x2a, 0x8a, 0x17, 0xea, 0x11, 0xaf, 0xc9, 0x97, 0x01,
                0xbe, 0xa8, 0x26, 0xcc,
            ]),
            Self::Qwen35SmallQ4Km => Some([
                0xf5, 0xb1, 0x4d, 0xa9, 0x89, 0x39, 0xb6, 0x0b, 0xbe, 0x10, 0x19, 0xa9, 0x64, 0xeb,
                0xa6, 0x56, 0x40, 0x7e, 0x1e, 0x0b, 0x64, 0xf1, 0xfe, 0x30, 0x03, 0xff, 0x6d, 0x65,
                0x0e, 0x93, 0xbf, 0xec,
            ]),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scope {
    pub epoch: u64,
    pub session: u64,
    pub context_revision: u64,
    pub project: Option<ProjectRevision>,
}
impl Scope {
    pub fn validate(self) -> Result<()> {
        if self.epoch == 0 || self.session == 0 || self.context_revision == 0 {
            return Err(Error::Invalid);
        }
        if let Some(project) = self.project {
            project.validate().map_err(|_| Error::Invalid)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RunId(pub(crate) u64);
impl RunId {
    pub const fn get(self) -> u64 {
        self.0
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TaskId(pub(crate) u8);
impl TaskId {
    pub fn new(id: u8) -> Result<Self> {
        (usize::from(id) < crate::TASKS)
            .then_some(Self(id))
            .ok_or(Error::Capacity)
    }
    pub const fn get(self) -> u8 {
        self.0
    }
    pub(crate) const fn index(self) -> usize {
        self.0 as usize
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StepId(pub(crate) u64);
impl StepId {
    pub const fn get(self) -> u64 {
        self.0
    }
}
/// Created by the orchestrator; no JSON field is deserialized into this stamp.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stamp {
    pub(crate) run: RunId,
    pub(crate) task: TaskId,
    pub(crate) step: StepId,
    pub(crate) scope: Scope,
}
impl Stamp {
    pub const fn run(self) -> RunId {
        self.run
    }
    pub const fn task(self) -> TaskId {
        self.task
    }
    pub const fn step(self) -> StepId {
        self.step
    }
    pub const fn scope(self) -> Scope {
        self.scope
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Router,
    Os,
    Studio,
    Reviewer,
}
impl Role {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Router => "router",
            Self::Os => "os",
            Self::Studio => "studio",
            Self::Reviewer => "reviewer",
        }
    }
    pub(crate) fn delegates(self, role: Self) -> bool {
        self == Self::Router || self == role || (self == Self::Studio && role == Self::Reviewer)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Domain {
    Os,
    Studio,
    Both,
}
impl Domain {
    pub fn allows(self, tool: ToolKind) -> bool {
        match self {
            Self::Both => true,
            Self::Os => tool.os(),
            Self::Studio => !tool.os(),
        }
    }
    pub(crate) fn role(self, role: Role) -> bool {
        match self {
            Self::Both => true,
            Self::Os => matches!(role, Role::Router | Role::Os),
            Self::Studio => role != Role::Os,
        }
    }
}

/// Erased on drop. Debug contains a length, not the prompt or model output.
#[derive(Clone, Eq, PartialEq)]
pub struct Words<const N: usize>(Text<N>);
impl<const N: usize> Words<N> {
    pub fn new(value: &str) -> Result<Self> {
        Text::new(value).map(Self).map_err(|_| Error::Invalid)
    }
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub(crate) fn text(&self) -> Text<N> {
        self.0
    }
}
impl<const N: usize> Default for Words<N> {
    fn default() -> Self {
        Self(Text::EMPTY)
    }
}
impl<const N: usize> core::fmt::Debug for Words<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Words")
            .field("bytes", &self.as_str().len())
            .finish_non_exhaustive()
    }
}
impl<const N: usize> Drop for Words<N> {
    fn drop(&mut self) {
        self.clear();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskState {
    Queued,
    Generating,
    Children,
    Tools,
    Review,
    Complete,
    Failed,
    Cancelled,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Idle,
    Running,
    Review,
    Context,
    Cancelling,
    Complete,
    Failed,
    Cancelled,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Advance {
    Progress,
    Waiting,
    Backpressure,
    Finished,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReviewId(pub(crate) Stamp);
impl ReviewId {
    pub const fn stamp(self) -> Stamp {
        self.0
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Read,
    Navigated,
    Committed,
    Failed(Error),
    Indeterminate,
}

/// Progress is inert metadata. A tool receipt is supplied only by ToolBroker,
/// never inferred from the assistant saying that an action has succeeded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    Started {
        run: RunId,
    },
    Task {
        run: RunId,
        task: TaskId,
        state: TaskState,
    },
    Intention {
        stamp: Stamp,
        kind: ToolKind,
        label: Words<96>,
    },
    Review {
        id: ReviewId,
        kind: ToolKind,
    },
    Receipt {
        stamp: Stamp,
        kind: ToolKind,
        outcome: Outcome,
    },
    ContextRequired {
        run: RunId,
        scope: Scope,
    },
    Finished {
        run: RunId,
        state: State,
        error: Option<Error>,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Statistics {
    pub tasks: u8,
    pub generations: u8,
    pub tools: u8,
    pub awaiting_review: bool,
}
