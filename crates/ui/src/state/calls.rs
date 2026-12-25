//! One public call surface across locked and unlocked sessions; no caller data.
use super::*;
use crate::{
    calls::Request,
    navigation::{Animation, Direction, Motion, Spec},
};
use gen_app_contract::telephony::{CallAction, CallId, CallState, PublicCall, PublicCalls};
use gen_hal::connectivity::Failure;

pub(crate) struct Calls {
    pub snapshot: PublicCalls,
    pub expanded: bool,
    pub motion: Option<Motion<i32>>,
    pub pending: Option<Request>,
    pub failure: Option<Failure>,
    touch: Option<(Option<Action>, i32, i32)>,
    next: u64,
}
impl Calls {
    pub const fn new() -> Self {
        Self {
            snapshot: PublicCalls::EMPTY,
            expanded: false,
            motion: None,
            pending: None,
            failure: None,
            touch: None,
            next: 0,
        }
    }
}
impl UiState {
    pub fn apply_public_calls(&mut self, mut value: PublicCalls, now: u64) -> bool {
        let previous = self.calls.snapshot;
        for i in 0..value.calls.len() {
            if let Some(current) = value.calls[i]
                && value.calls[..i]
                    .iter()
                    .flatten()
                    .any(|old| old.call.id == current.call.id)
            {
                return false;
            }
        }
        for call in value.calls.iter_mut().flatten() {
            call.call.network_id = None;
        }
        if value.modem_epoch < previous.modem_epoch
            || value.modem_epoch == previous.modem_epoch && value.revision <= previous.revision
        {
            return false;
        }
        let incoming =
            value.calls.iter().flatten().any(|v| {
                v.call.state == CallState::Incoming
                    && !previous.calls.iter().flatten().any(|old| {
                        old.call.id == v.call.id && old.call.state == CallState::Incoming
                    })
            });
        let outgoing = value.calls.iter().flatten().any(|v| {
            v.call.state == CallState::Dialling
                && !previous
                    .calls
                    .iter()
                    .flatten()
                    .any(|old| old.call.id == v.call.id)
        });
        self.calls.snapshot = value;
        if self.calls.pending.is_some_and(|r| {
            r.modem_epoch != value.modem_epoch
                || !value
                    .calls
                    .iter()
                    .flatten()
                    .any(|v| v.call.id == r.call && v.call.state != CallState::Ended)
        }) {
            self.calls.pending = None;
            self.calls.failure = None;
        }
        if incoming {
            if self.screen_off() && !self.power_visible() {
                self.wake_screen();
            }
            self.expand_calls(true, now);
        } else if outgoing && !self.session_covered() {
            self.expand_calls(true, now);
        } else if self.public_call_count() == 0 {
            self.calls.expanded = false;
            self.calls.motion = None;
            self.calls.pending = None;
            self.calls.failure = None;
            self.calls.touch = None;
        }
        self.mark_dirty();
        true
    }
    pub fn public_call_count(&self) -> usize {
        self.calls
            .snapshot
            .calls
            .iter()
            .flatten()
            .filter(|v| v.call.state != CallState::Ended)
            .count()
    }
    pub fn public_call(&self, index: usize) -> Option<PublicCall> {
        self.calls
            .snapshot
            .calls
            .iter()
            .flatten()
            .filter(|v| v.call.state != CallState::Ended)
            .nth(index)
            .copied()
    }
    pub fn public_calls_expanded(&self) -> bool {
        self.calls.expanded && self.public_call_count() > 0 && !self.power_visible()
    }
    pub fn public_calls_visible(&self) -> bool {
        self.public_call_count() > 0 && !self.power_visible() && !self.screen_off()
    }
    pub fn public_calls_progress(&self, now: u64) -> i32 {
        self.calls
            .motion
            .map_or(if self.calls.expanded { 1024 } else { 0 }, |m| {
                crate::launcher_space::mix(m.from, m.to, m.progress(now))
            })
    }
    pub(crate) fn calls_animating(&self, now: u64) -> bool {
        self.public_calls_visible() && self.calls.motion.is_some_and(|m| m.active(now))
    }
    pub(crate) fn calls_final_frame(&self) -> bool {
        self.calls.motion.is_some_and(|m| m.active(self.last_frame))
    }
    pub(crate) fn advance_calls(&mut self, now: u64) {
        if self.calls.motion.is_some_and(|m| !m.active(now)) {
            self.calls.motion = None;
            self.mark_dirty();
        }
    }
    pub fn expand_calls(&mut self, expanded: bool, now: u64) {
        if self.public_call_count() == 0 {
            return;
        }
        let from = self.public_calls_progress(now);
        let to = if expanded { 1024 } else { 0 };
        self.calls.expanded = expanded;
        self.calls.touch = None;
        self.back_gesture = None;
        self.native_routes.cancel_motion();
        self.press = None;
        self.drag = None;
        self.keyboard.blur();
        self.calls.motion = (!self.reduced_motion
            && self.navigation_spec().animation != Animation::None
            && from != to)
            .then(|| {
                Motion::new(
                    from,
                    to,
                    Direction::Forward,
                    Spec::new(self.navigation_spec().animation, 200),
                    now,
                )
            });
        self.mark_dirty();
    }
    pub fn call_action_enabled(&self, id: CallId, action: CallAction) -> bool {
        if self.calls.pending.is_some() || !self.public_calls_visible() {
            return false;
        }
        let Some(value) = self
            .calls
            .snapshot
            .calls
            .iter()
            .flatten()
            .find(|v| v.call.id == id)
        else {
            return false;
        };
        if value.pending || matches!(value.call.state, CallState::Ended | CallState::Releasing) {
            return false;
        }
        if action == CallAction::Hangup {
            return true;
        }
        if self.calls.snapshot.reconciliation_required
            || (!self.calls.snapshot.allowed && !value.call.emergency)
        {
            return false;
        }
        match action {
            CallAction::Answer => value.call.state == CallState::Incoming,
            CallAction::Hold => {
                !self.session_covered()
                    && value.hold_supported
                    && value.call.state == CallState::Active
            }
            CallAction::Resume => {
                !self.session_covered()
                    && value.hold_supported
                    && value.call.state == CallState::Held
            }
            CallAction::Hangup => true,
        }
    }
    pub(crate) fn public_call_action(
        &mut self,
        action: Action,
        now: u64,
    ) -> Option<Option<Effect>> {
        match action {
            Action::CallExpand => {
                self.expand_calls(true, now);
                Some(None)
            }
            Action::CallMinimize => {
                self.expand_calls(false, now);
                Some(None)
            }
            Action::CallControl(call, action) => {
                if !self.call_action_enabled(call, action) {
                    return Some(None);
                }
                let value = self
                    .calls
                    .snapshot
                    .calls
                    .iter()
                    .flatten()
                    .find(|v| v.call.id == call)?;
                let Some(id) = self.calls.next.checked_add(1) else {
                    self.calls.failure = Some(Failure::Capacity);
                    self.mark_dirty();
                    return Some(None);
                };
                let request = Request {
                    id,
                    modem_epoch: self.calls.snapshot.modem_epoch,
                    subscription: value.call.subscription,
                    call,
                    action,
                };
                self.calls.next = id;
                self.calls.pending = Some(request);
                self.calls.failure = None;
                self.mark_dirty();
                Some(Some(Effect::CallAction(request)))
            }
            _ => None,
        }
    }
    pub fn complete_call_action(&mut self, request: Request, result: Result<(), Failure>) -> bool {
        if self.calls.pending != Some(request)
            || request.modem_epoch != self.calls.snapshot.modem_epoch
        {
            return false;
        }
        self.calls.pending = None;
        self.calls.failure = result.err();
        self.mark_dirty();
        true
    }
    pub(crate) fn calls_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        if !self.public_calls_visible() {
            self.calls.touch = None;
            return None;
        }
        let phase = if !layout::CANVAS.contains(x, y) {
            Phase::Cancel
        } else {
            phase
        };
        let layout = crate::layout::calls::Layout::new(self, now);
        if !self.public_calls_expanded()
            && self.calls.motion.is_none()
            && self.calls.touch.is_none()
            && !layout.surface.contains(x, y)
        {
            return None;
        }
        if self.public_calls_expanded() && self.back_pointer(x, y, phase, now) {
            self.calls.touch = None;
            return Some(None);
        }
        let target = crate::layout::calls::hit(self, x, y, now);
        match phase {
            Phase::Down => {
                self.calls.touch = Some((target, x, y));
                self.mark_dirty();
            }
            Phase::Move => {
                if self
                    .calls
                    .touch
                    .is_some_and(|(_, ox, oy)| (x - ox).abs() > 14 || (y - oy).abs() > 14)
                {
                    self.calls.touch = Some((None, x, y));
                }
            }
            Phase::Up => {
                let selected = self
                    .calls
                    .touch
                    .take()
                    .and_then(|(a, _, _)| a)
                    .filter(|a| Some(*a) == target);
                self.mark_dirty();
                return Some(selected.and_then(|a| self.public_call_action(a, now).flatten()));
            }
            Phase::Cancel => {
                self.calls.touch = None;
                self.mark_dirty();
            }
        }
        Some(None)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn call_presentation_is_bounded_public_metadata() {
        extern crate std;
        let bytes = core::mem::size_of::<super::Calls>();
        std::println!("Public calls UI owner: {bytes} bytes");
        assert!(bytes <= 512);
    }
}
