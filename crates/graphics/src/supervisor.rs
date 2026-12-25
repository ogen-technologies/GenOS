//! Recovery is explicit and fail-closed; only a verified stopped device can fall back.
use crate::GraphicsError;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Starting,
    Active,
    Recovering,
    Cpu,
    Unavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    Pending,
    Ready,
    Unavailable,
}
pub struct GraphicsSupervisor {
    state: State,
    reason: Option<GraphicsError>,
}
impl Default for GraphicsSupervisor {
    fn default() -> Self {
        Self::new()
    }
}
impl GraphicsSupervisor {
    pub const fn new() -> Self {
        Self {
            state: State::Starting,
            reason: None,
        }
    }
    pub const fn state(&self) -> State {
        self.state
    }
    pub const fn reason(&self) -> Option<GraphicsError> {
        self.reason
    }
    pub fn activated(&mut self, accelerated: bool) {
        if self.state == State::Starting {
            self.state = if accelerated {
                State::Active
            } else {
                State::Cpu
            };
        }
    }
    pub fn fault(&mut self, reason: GraphicsError, stopped: bool) {
        self.reason = Some(reason);
        self.state = if stopped {
            State::Recovering
        } else {
            State::Unavailable
        };
    }
    pub fn recover(&mut self, status: Recovery) {
        if self.state == State::Recovering {
            self.state = match status {
                Recovery::Pending => State::Recovering,
                Recovery::Ready => State::Cpu,
                Recovery::Unavailable => State::Unavailable,
            };
        }
    }
}
