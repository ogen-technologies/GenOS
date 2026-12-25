//! Optional Home affordance. Only the service supplies admitted capabilities.
use super::*;
use gen_system::assistant::{Command, Preferences, Projection, Request, Snapshot};

pub(crate) struct AssistantUi {
    pub snapshot: Snapshot,
    current: Option<Request>,
    pending: bool,
    generation: u64,
    loaded_epoch: Option<u64>,
    cancel: bool,
}

impl AssistantUi {
    pub const fn new() -> Self {
        Self {
            snapshot: Snapshot::UNAVAILABLE,
            current: None,
            pending: false,
            generation: 0,
            loaded_epoch: None,
            cancel: false,
        }
    }
    pub fn clear(&mut self, live: bool) {
        self.cancel |= live
            || (self.pending
                && self
                    .current
                    .is_some_and(|request| request.command == Command::Begin));
        self.snapshot = Snapshot::UNAVAILABLE;
        self.current = None;
        self.pending = false;
        self.loaded_epoch = None;
    }
}
impl UiState {
    pub fn apply_assistant(&mut self, projection: Projection, epoch: u64) -> bool {
        if epoch != self.connectivity_epoch()
            || self.session_covered()
            || self.assistant == projection
        {
            return false;
        }
        self.assistant = projection;
        self.mark_dirty();
        true
    }
    pub fn apply_assistant_response(&mut self, request: Request, snapshot: Snapshot) -> bool {
        if request.epoch != self.connectivity_epoch() || self.assistant_ui.current != Some(request)
        {
            return false;
        }
        if self.session_covered() {
            // Cancellation is a public negative acknowledgement. Retire its
            // pending bit without importing preferences under a private cover.
            if request.command != Command::Cancel {
                return false;
            }
            self.assistant_ui.current = None;
            self.assistant_ui.pending = false;
            return true;
        }
        self.assistant_ui.snapshot = snapshot;
        self.assistant_ui.loaded_epoch = Some(request.epoch);
        self.assistant_ui.pending = false;
        self.assistant = snapshot.projection;
        if matches!(request.command, Command::Configure(_)) {
            self.invalidate_assistant_intent();
        }
        self.mark_dirty();
        true
    }
    pub fn assistant_snapshot(&self) -> Snapshot {
        self.assistant_ui.snapshot
    }
    pub fn assistant_pending(&self) -> bool {
        self.assistant_ui.pending
    }
    pub fn assistant_on_home(&self) -> bool {
        self.screen == Screen::Home
            && self.modal.is_none()
            && !self.session_covered()
            && (self.assistant.replaces_home_search() || self.assistant_intent_available())
    }
    pub(crate) fn home_query_icon(&self) -> crate::icons::Icon {
        if self.assistant_on_home() {
            if self.assistant.voice && !self.assistant_intent_available() {
                crate::icons::Icon::Mic
            } else {
                crate::icons::Icon::Star
            }
        } else {
            crate::icons::Icon::Search
        }
    }
    fn queue_assistant(&mut self, command: Command) -> Option<Effect> {
        if (self.session_covered() || self.assistant_ui.pending) && command != Command::Cancel {
            return None;
        }
        let generation = self.assistant_ui.generation.checked_add(1)?;
        let request = Request {
            generation,
            epoch: self.connectivity_epoch(),
            command,
        };
        self.assistant_ui.generation = generation;
        if command == Command::Cancel {
            self.assistant_ui.cancel = false;
        }
        self.assistant_ui.current = Some(request);
        self.assistant_ui.pending = true;
        self.assistant_ui.snapshot.error = None;
        self.mark_dirty();
        Some(Effect::Assistant(request))
    }
    pub(super) fn assistant_request(&mut self) -> Option<Effect> {
        if !self.assistant_on_home() {
            return None;
        }
        if self.assistant_intent_available() {
            return self.assistant_intent_request(
                gen_system::assistant::intent::Command::Open(
                    gen_system::assistant::intent::Source::Home,
                ),
                self.last_frame,
            );
        }
        self.queue_assistant(
            if self.assistant.availability == gen_system::assistant::Availability::Busy
                || self.assistant_ui.pending
            {
                Command::Cancel
            } else {
                Command::Begin
            },
        )
    }
    pub fn configure_assistant(&mut self, preferences: Preferences) -> Option<Effect> {
        self.queue_assistant(Command::Configure(preferences))
    }
    pub fn take_assistant_request(&mut self) -> Option<Effect> {
        if let Some(effect) = self.take_assistant_intent_request(false) {
            return Some(effect);
        }
        if self.assistant_ui.cancel {
            return self.queue_assistant(Command::Cancel);
        }
        if self.assistant.availability == gen_system::assistant::Availability::Busy
            && self.assistant.phase != gen_system::assistant::Phase::Review
            && (!self.assistant_on_home() || self.session_covered())
            && self
                .assistant_ui
                .current
                .is_none_or(|r| r.command != Command::Cancel)
        {
            return self.queue_assistant(Command::Cancel);
        }
        if !self.session_covered()
            && !self.assistant_ui.pending
            && self.assistant_ui.loaded_epoch != Some(self.connectivity_epoch())
        {
            return self.queue_assistant(Command::Refresh);
        }
        if self.assistant_ui.pending {
            None
        } else {
            self.take_assistant_intent_request(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn assistant_projection_and_request_have_a_fixed_metadata_budget() {
        assert!(core::mem::size_of::<AssistantUi>() <= 128);
    }
}
