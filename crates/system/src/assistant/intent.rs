//! Inert UI/service messages for the local orchestrator. A request, source or
//! review number is not a runtime capability; the trusted owner revalidates it.
use crate::Error;
use zeroize::Zeroize;
pub const INPUT_BYTES: usize = 512;
pub const PROGRESS_ROWS: usize = 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    Home,
    Studio { project: [u8; 32], revision: u64 },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Destination {
    Home,
    Applications,
    Supervision,
    Settings,
    Communication,
}
impl Source {
    pub fn validate(self) -> Result<(), Error> {
        match self {
            Self::Home => Ok(()),
            Self::Studio { project, revision } if project != [0; 32] && revision != 0 => Ok(()),
            _ => Err(Error::Invalid),
        }
    }
}
/// Public selection metadata, not a substitute for current native principal,
/// vault session, user confirmation, policy or project ownership checks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourceContextScoped {
    pub source: Source,
    pub epoch: u64,
    pub session: u64,
    pub context_revision: u64,
}
impl SourceContextScoped {
    pub fn validate(self) -> Result<(), Error> {
        self.source.validate()?;
        if self.epoch == 0 || self.session == 0 || self.context_revision == 0 {
            Err(Error::Invalid)
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Refresh,
    Open(Source),
    Submit,
    Cancel,
    Confirm { run: u64, step: u64, approved: bool },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub generation: u64,
    pub epoch: u64,
    pub command: Command,
}
impl Request {
    pub fn validate(self) -> Result<(), Error> {
        if self.generation == 0 {
            return Err(Error::Invalid);
        }
        match self.command {
            Command::Open(source) => source.validate(),
            Command::Confirm { run, step, .. } if run == 0 || step == 0 => Err(Error::Invalid),
            _ => Ok(()),
        }
    }
}
/// Private owned text, moved independently of Copy gesture/effect metadata.
#[derive(Clone, Eq, PartialEq)]
pub struct Text<const N: usize> {
    bytes: [u8; N],
    len: u16,
}
impl<const N: usize> Text<N> {
    pub const fn empty() -> Self {
        Self {
            bytes: [0; N],
            len: 0,
        }
    }
    pub fn new(value: &str) -> Result<Self, Error> {
        if value.len() > N || value.len() > u16::MAX as usize {
            return Err(Error::Capacity);
        }
        if value.chars().any(|c|(c.is_control()&&!matches!(c,'\n'|'\t'))||matches!(c,'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')){return Err(Error::Invalid);}
        let mut text = Self::empty();
        text.bytes[..value.len()].copy_from_slice(value.as_bytes());
        text.len = value.len() as u16;
        Ok(text)
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..usize::from(self.len)]).expect("validated private UTF-8")
    }
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn clear(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
    }
}
impl<const N: usize> Default for Text<N> {
    fn default() -> Self {
        Self::empty()
    }
}
impl<const N: usize> core::fmt::Debug for Text<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AssistantText")
            .field("bytes", &self.len)
            .finish_non_exhaustive()
    }
}
impl<const N: usize> Drop for Text<N> {
    fn drop(&mut self) {
        self.clear();
    }
}
/// User-selected purpose. A model cannot turn a question into evidence that an
/// operation happened, or grant itself authority by classifying a subtask.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Purpose {
    #[default]
    Question,
    Change,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Input {
    text: Text<INPUT_BYTES>,
    purpose: Purpose,
}
impl Input {
    pub fn new(value: &str) -> Result<Self, Error> {
        Self::with_purpose(value, Purpose::Question)
    }
    pub fn with_purpose(value: &str, purpose: Purpose) -> Result<Self, Error> {
        Ok(Self {
            text: Text::new(value)?,
            purpose,
        })
    }
    pub fn as_str(&self) -> &str {
        self.text.as_str()
    }
    pub const fn purpose(&self) -> Purpose {
        self.purpose
    }
    pub const fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
    pub fn clear(&mut self) {
        self.text.clear();
        self.purpose = Purpose::Question;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Closed,
    Unavailable,
    Input,
    Routing,
    Working,
    Review,
    AwaitingContext,
    SuspendedBudget,
    Cancelling,
    Complete,
    Failed,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tool {
    OsInspect,
    OsNavigate,
    OsControl,
    OsAction,
    StudioInspect,
    StudioValidate,
    StudioNavigate,
    StudioPatch,
    StudioAuthoring,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Receipt {
    Read,
    Navigated,
    Committed,
    Denied,
    Cancelled,
    Indeterminate,
    Failed,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub step: u64,
    pub tool: Tool,
    pub label: Text<96>,
    pub receipt: Option<Receipt>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Review {
    pub run: u64,
    pub step: u64,
    pub tool: Tool,
    pub label: Text<96>,
    /// All arguments are shown in Projection.answer. Partial reviews cannot
    /// authorize an operation; the next request must use a smaller step.
    pub complete: bool,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Projection {
    pub request: Request,
    pub revision: u64,
    pub available: bool,
    pub source: Source,
    pub run: u64,
    pub phase: Phase,
    pub task_count: u8,
    pub completed: u8,
    pub generations: u8,
    pub tools: u8,
    pub rows: [Option<Row>; PROGRESS_ROWS],
    pub review: Option<Review>,
    pub answer: Text<512>,
    pub error: Option<Error>,
}
impl Projection {
    pub fn unavailable(request: Request) -> Self {
        Self {
            request,
            revision: 1,
            available: false,
            source: Source::Home,
            run: 0,
            phase: Phase::Unavailable,
            task_count: 0,
            completed: 0,
            generations: 0,
            tools: 0,
            rows: core::array::from_fn(|_| None),
            review: None,
            answer: Text::empty(),
            error: None,
        }
    }
    pub fn clear(&mut self) {
        self.available = false;
        self.phase = Phase::Closed;
        self.rows.fill_with(|| None);
        self.review = None;
        self.answer.clear();
        self.run = 0;
        self.task_count = 0;
        self.completed = 0;
        self.generations = 0;
        self.tools = 0;
        self.source = Source::Home;
        self.error = None;
    }
}
const _: () = assert!(core::mem::size_of::<Projection>() <= 2048);
