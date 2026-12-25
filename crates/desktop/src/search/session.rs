//! Bounded search lifecycle, independent of presentation and transport.
use super::Query;
use crate::{account::CloudError, catalog::AppId, text::TextBuffer};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchContext {
    Home,
    Applications(crate::orbit::Level),
    Widgets,
    Communication(gen_app_contract::communication::Tab),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Simple,
    Assistant,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RequestId(u64);

/// Opaque provider identity. A result never supplies executable code or a URL.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    Application(AppId),
    Service([u8; 16]),
}
#[derive(Clone, Copy)]
pub struct Suggestion {
    pub title: TextBuffer<64>,
    pub detail: TextBuffer<96>,
    pub target: Target,
}
pub enum Response {
    Suggestions([Option<Suggestion>; 3]),
    Answer(TextBuffer<512>),
}
impl Response {
    fn clear(&mut self) {
        match self {
            Self::Suggestions(items) => {
                for item in items.iter_mut().flatten() {
                    item.title.clear();
                    item.detail.clear();
                }
                items.fill(None);
            }
            Self::Answer(text) => text.clear(),
        }
    }
}
impl Drop for Response {
    fn drop(&mut self) {
        self.clear();
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Editing,
    Pending,
    Ready,
    Failed(CloudError),
}
/// Owned only for an explicit submission. No ambient widget/app data is added.
pub struct Request {
    pub id: RequestId,
    pub mode: Mode,
    pub context: SearchContext,
    query: Query,
}
impl Request {
    pub fn query(&self) -> &Query {
        &self.query
    }
}
impl Drop for Request {
    fn drop(&mut self) {
        self.query.clear();
    }
}
pub struct Session {
    query: Query,
    mode: Mode,
    context: SearchContext,
    sequence: u64,
    pending: Option<RequestId>,
    response: Option<Response>,
    status: Status,
    token: Option<u64>,
}
impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}
impl Session {
    pub const fn new() -> Self {
        Self {
            query: Query::new(),
            mode: Mode::Simple,
            context: SearchContext::Home,
            sequence: 0,
            pending: None,
            response: None,
            status: Status::Editing,
            token: Some(0),
        }
    }
    pub fn query(&self) -> &Query {
        &self.query
    }
    pub fn context(&self) -> SearchContext {
        self.context
    }
    /// A return destination borrows this query only while its identity remains
    /// current. Exhaustion disables restoration instead of reusing an old key.
    pub fn token(&self) -> Option<u64> {
        self.token
    }
    fn changed(&mut self) {
        self.token = self.token.and_then(|token| token.checked_add(1));
    }
    pub fn set_context(&mut self, context: SearchContext) {
        if self.context != context {
            self.cancel();
            self.query.clear();
            self.mode = Mode::Simple;
            self.context = context;
            self.changed();
        }
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    pub fn status(&self) -> Status {
        self.status
    }
    pub fn response(&self) -> Option<&Response> {
        self.response.as_ref()
    }
    pub fn edit(&mut self, operation: impl FnOnce(&mut Query)) {
        let mut previous = self.query;
        operation(&mut self.query);
        if previous.as_str() != self.query.as_str() {
            self.cancel();
            self.changed();
        }
        previous.clear();
    }
    pub fn set_mode(&mut self, mode: Mode) {
        if self.mode != mode {
            self.mode = mode;
            self.cancel();
            self.changed();
        }
    }
    pub fn begin(&mut self) -> Option<RequestId> {
        if self.query.as_str().trim().is_empty() || self.pending.is_some() {
            return None;
        }
        self.sequence = self.sequence.checked_add(1)?;
        self.response = None;
        let id = RequestId(self.sequence);
        self.pending = Some(id);
        self.status = Status::Pending;
        Some(id)
    }
    pub fn request(&self, id: RequestId) -> Option<Request> {
        (self.pending == Some(id)).then_some(Request {
            id,
            mode: self.mode,
            context: self.context,
            query: self.query,
        })
    }
    pub fn complete(&mut self, id: RequestId, result: Result<Response, CloudError>) -> bool {
        if self.pending != Some(id) {
            return false;
        }
        self.pending = None;
        match result {
            Ok(response) => {
                self.response = Some(response);
                self.status = Status::Ready;
            }
            Err(error) => {
                self.response = None;
                self.status = Status::Failed(error);
            }
        }
        true
    }
    pub fn cancel(&mut self) {
        self.pending = None;
        self.response = None;
        self.status = Status::Editing;
    }
    pub fn clear(&mut self) {
        self.cancel();
        self.query.clear();
        self.mode = Mode::Simple;
        self.changed();
        // Keep the sequence: a response from before a lock must stay obsolete.
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.clear();
    }
}
