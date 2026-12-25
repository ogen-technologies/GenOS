//! Owned, bounded notification presentation; activation never trusts a list index.
use super::*;
use alloc::boxed::Box;
use gen_app_contract::notifications::{
    CAPACITY, Entry, Origin, Projection, Token, management as prefs,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Inbox(Option<Origin>),
    Preferences,
    Manage(prefs::Command),
}

pub(crate) struct Notifications {
    revision: u64,
    epoch: u64,
    redacted: bool,
    pub refresh: bool,
    entries: [Option<Entry>; CAPACITY],
    filter: Option<Origin>,
    preferences_view: bool,
    preferences: Option<Box<prefs::Projection>>,
    pending: Option<prefs::Request>,
    queued: Option<prefs::Request>,
    generation: u64,
    error: Option<gen_app_contract::AppError>,
    banner: Option<(Token, u64, u64)>,
    capsules: u8,
}
impl Notifications {
    pub const fn new() -> Self {
        Self {
            revision: 0,
            epoch: 0,
            redacted: false,
            refresh: true,
            entries: [const { None }; CAPACITY],
            filter: None,
            preferences_view: false,
            preferences: None,
            pending: None,
            queued: None,
            generation: 0,
            error: None,
            banner: None,
            capsules: 0,
        }
    }
    pub fn redact(&mut self) {
        for entry in self.entries.iter_mut().flatten() {
            entry.redact();
        }
        self.redacted = true;
        self.refresh = true;
        self.preferences = None;
        self.pending = None;
        self.queued = None;
        self.banner = None;
    }
    pub fn clear(&mut self) {
        let generation = self.generation;
        *self = Self::new();
        self.generation = generation;
    }
}
impl UiState {
    pub fn take_notification_refresh(&mut self) -> Option<Effect> {
        if !self.notifications.refresh
            || self.session_covered()
            || (!self.secure_storage && self.modal != Some(Modal::Notifications))
        {
            return None;
        }
        self.notifications.refresh = false;
        Some(Effect::RefreshNotifications {
            epoch: self.connectivity_epoch(),
        })
    }
    /// Targets come from authenticated notification activation; the journal
    /// revalidates their exact identity and scope before exposing any contents.
    pub fn open_notification_target(
        &mut self,
        target: gen_app_contract::notifications::Target,
        now: u64,
    ) -> Option<Effect> {
        use gen_app_contract::{
            communication::{CallFilter, CallsPage, Route},
            notifications::Target,
        };
        if self.session_covered() || !target.valid() {
            return None;
        }
        match target {
            Target::Conversation { .. } | Target::CallHistory { .. } => {
                let route = if matches!(target, Target::Conversation { .. }) {
                    Route::Messages
                } else {
                    Route::Calls(CallsPage::History(CallFilter::All))
                };
                let _ = self.activate(Action::CommunicationRoute(route), now);
                self.communication.projection.history = None;
                self.request_communication(
                    gen_app_contract::communication::Command::OpenNotification(target),
                )
            }
            Target::Call { subscription, call } => {
                if (0..self.public_call_count())
                    .filter_map(|i| self.public_call(i))
                    .any(|p| p.call.id.raw() == call && p.call.subscription.raw() == subscription)
                {
                    self.expand_calls(true, now);
                    None
                } else {
                    // A live call identity is never reinterpreted as a journal id.
                    None
                }
            }
            Target::Application { application, .. } => {
                self.activate(Action::Launch(application), now)
            }
            Target::System { code: 1 } => {
                self.navigate(crate::settings::SettingsPage::Battery.screen(), now);
                None
            }
            Target::System { .. } => None,
            Target::Summary { .. } => None,
        }
    }
    /// Epoch is captured by the supervisor; stale/private locked content never
    /// reappears after the synchronous revocation erase.
    pub fn apply_notifications(&mut self, value: Projection, epoch: u64) -> bool {
        self.apply_notifications_at(value, epoch, self.last_frame)
    }
    pub fn apply_notifications_at(&mut self, mut value: Projection, epoch: u64, now: u64) -> bool {
        if epoch != self.connectivity_epoch()
            || (self.notifications.epoch == epoch
                && value.revision <= self.notifications.revision
                && (!self.notifications.redacted || self.session_covered()))
        {
            return false;
        }
        let new_alert = value.revision > self.notifications.revision;
        if self.session_covered() {
            for entry in value.entries.iter_mut().flatten() {
                entry.redact();
            }
        }
        value.entries.sort_unstable_by(|a, b| match (a, b) {
            (Some(a), Some(b)) => b
                .pinned
                .cmp(&a.pinned)
                .then_with(|| b.at.cmp(&a.at))
                .then_with(|| b.token.id.cmp(&a.token.id)),
            (Some(_), None) => core::cmp::Ordering::Less,
            (None, Some(_)) => core::cmp::Ordering::Greater,
            _ => core::cmp::Ordering::Equal,
        });
        self.notifications.revision = value.revision;
        self.notifications.epoch = epoch;
        self.notifications.redacted = self.session_covered();
        self.notifications.entries = value.entries;
        if new_alert
            && let Some(alert) = value.alert
            && alert.banner
            && !self.session_covered()
            && self
                .notifications
                .entries
                .iter()
                .flatten()
                .any(|e| e.token == alert.token && e.private)
        {
            self.notifications.banner = Some((alert.token, now, now.saturating_add(4000)));
        }
        if self.notifications.banner.is_some_and(|(token, _, _)| {
            !self
                .notifications
                .entries
                .iter()
                .flatten()
                .any(|e| e.token == token)
        }) {
            self.notifications.banner = None;
        }
        self.list_scroll
            .set_offset(self.list_scroll_offset(), self.list_max());
        self.mark_dirty();
        true
    }
    pub fn notification_count(&self) -> usize {
        self.notifications.entries.iter().flatten().count()
    }
    /// Public aggregate only. The mailbox never projects application identity,
    /// title, route or any decrypted text from a locked push capsule.
    pub fn apply_push_pending(&mut self, count: u8) {
        let count = count.min(8);
        if self.notifications.capsules != count {
            self.notifications.capsules = count;
            self.mark_dirty();
        }
    }
    pub fn push_pending_count(&self) -> u8 {
        self.notifications.capsules
    }
    pub fn notification(&self, index: usize) -> Option<&Entry> {
        self.notifications.entries.get(index)?.as_ref()
    }
    pub fn notifications_button(&self, now: u64) -> crate::Rect {
        self.controls_layout(now).notifications()
    }
    pub fn notifications_back(&self) -> crate::Rect {
        layout::navigation::back(crate::Rect::new(28, 184, 424, 48), self.handedness())
    }
    pub(crate) fn activate_notification(&self, token: Token) -> Option<Effect> {
        (!self.session_covered()
            && (self.modal == Some(Modal::Notifications)
                || self.modal.is_none() && self.screen == Screen::Home)
            && self
                .notifications
                .entries
                .iter()
                .flatten()
                .any(|e| e.token == token && e.private && e.target.valid()))
        .then_some(Effect::Notification(token))
    }
}

impl UiState {
    pub fn notification_control(&mut self, control: Control, now: u64) -> Option<Effect> {
        if self.session_covered() {
            return None;
        }
        if self.modal != Some(Modal::Notifications) {
            self.open(Modal::Notifications, now);
        }
        match control {
            Control::Inbox(origin) => {
                self.notifications.filter = origin;
                self.notifications.preferences_view = false;
                self.list_scroll.set_offset(0, 0);
                self.mark_dirty();
                None
            }
            Control::Preferences => {
                self.notifications.preferences_view = true;
                self.list_scroll.set_offset(0, 0);
                self.manage_notification(prefs::Command::Refresh, now)
            }
            Control::Manage(command) => self.manage_notification(command, now),
        }
    }
    pub fn manage_notification(&mut self, command: prefs::Command, _now: u64) -> Option<Effect> {
        if self.session_covered()
            || self.modal != Some(Modal::Notifications)
            || self.notifications.pending.is_some()
        {
            return None;
        }
        let generation = self.notifications.generation.checked_add(1)?;
        let request = prefs::Request {
            generation,
            epoch: self.connectivity_epoch(),
            revision: self
                .notifications
                .preferences
                .as_ref()
                .map_or(self.notifications.revision, |p| p.revision),
            command,
        };
        self.notifications.generation = generation;
        self.notifications.pending = Some(request);
        self.notifications.queued = Some(request);
        self.notifications.error = None;
        self.mark_dirty();
        None
    }
    pub fn take_notification_management(&mut self) -> Option<Effect> {
        self.notifications
            .queued
            .take()
            .map(Effect::NotificationManage)
    }
    pub fn apply_notification_preferences(
        &mut self,
        request: prefs::Request,
        projection: prefs::Projection,
        error: Option<gen_app_contract::AppError>,
    ) -> bool {
        if self.notifications.pending != Some(request) {
            return false;
        }
        self.notifications.pending = None;
        self.notifications.queued = None;
        if self.session_covered()
            || request.epoch != self.connectivity_epoch()
            || self.modal != Some(Modal::Notifications)
        {
            return false;
        }
        self.notifications.error = error;
        if error.is_none() || error == Some(gen_app_contract::AppError::StaleInstance) {
            if projection.focus {
                self.notifications.banner = None;
            }
            self.notifications.preferences = Some(Box::new(projection));
        }
        self.mark_dirty();
        true
    }
    pub fn close_notification_preferences(&mut self, _now: u64) -> bool {
        if self.modal == Some(Modal::Notifications) && self.notifications.preferences_view {
            self.notifications.preferences_view = false;
            self.list_scroll.set_offset(0, 0);
            self.mark_dirty();
            true
        } else {
            false
        }
    }
    pub fn notification_preferences_visible(&self) -> bool {
        self.notifications.preferences_view
    }
    pub fn notification_pending(&self) -> bool {
        self.notifications.pending.is_some()
    }
    pub fn notification_error(&self) -> bool {
        self.notifications.error.is_some()
    }
    pub fn notification_preferences(&self) -> Option<&prefs::Projection> {
        self.notifications.preferences.as_deref()
    }
    pub fn notification_list_layout(&self) -> layout::ListLayout {
        let top = if self.notifications.preferences_view {
            364
        } else {
            312
        };
        layout::ListLayout {
            viewport: crate::Rect::new(28, top, 424, layout::bottom(766) - top),
            row_height: if self.notifications.preferences_view {
                124
            } else {
                104
            },
        }
    }
    pub fn notification_list_count(&self) -> usize {
        if self.notifications.preferences_view {
            self.notifications
                .preferences
                .as_ref()
                .map_or(0, |p| 1 + p.channels.iter().flatten().count())
        } else {
            self.notifications
                .entries
                .iter()
                .flatten()
                .filter(|e| {
                    self.notifications
                        .filter
                        .is_none_or(|origin| origin == e.origin())
                })
                .count()
        }
    }
    pub fn notification_list_entry(&self, index: usize) -> Option<&Entry> {
        self.notifications
            .entries
            .iter()
            .flatten()
            .filter(|e| {
                self.notifications
                    .filter
                    .is_none_or(|origin| origin == e.origin())
            })
            .nth(index)
    }
    pub fn notification_list_channel(&self, index: usize) -> Option<&prefs::Channel> {
        self.notifications
            .preferences
            .as_ref()?
            .channels
            .iter()
            .flatten()
            .nth(index.checked_sub(1)?)
    }
    pub fn notification_filter(&self) -> Option<Origin> {
        self.notifications.filter
    }
    pub fn notification_policy_button(&self, index: usize, option: usize) -> crate::Rect {
        let row = self
            .notification_list_layout()
            .row(index, self.list_scroll_offset());
        crate::Rect::new(row.x + 12 + option as i32 * 80, row.y + 68, 72, 40)
    }
    pub fn notification_focus_rect(&self) -> crate::Rect {
        crate::Rect::new(28, 252, 424, 44)
    }
    pub fn notification_push_rect(&self) -> crate::Rect {
        crate::Rect::new(28, 304, 424, 44)
    }
    pub fn notification_preferences_rect(&self) -> crate::Rect {
        crate::Rect::new(372, 252, 80, 44)
    }
    /// Read-only diagnostic geometry shares the exact drawing/hit rectangles.
    pub fn notification_preferences_target(&self, action: &str, now: u64) -> Option<crate::Rect> {
        if self.session_covered()
            || self.modal != Some(Modal::Notifications)
            || self.transitioning(now)
            || self.notification_pending()
        {
            return None;
        }
        match action {
            "preferences" if !self.notification_preferences_visible() => {
                Some(self.notification_preferences_rect())
            }
            "push"
                if self.notification_preferences_visible()
                    && self.notification_preferences().is_some() =>
            {
                Some(self.notification_push_rect())
            }
            "focus"
                if self.notification_preferences_visible()
                    && self.notification_preferences().is_some() =>
            {
                Some(self.notification_focus_rect())
            }
            "back" => Some(self.notifications_back()),
            _ => None,
        }
    }
    pub fn notification_hit(&self, x: i32, y: i32, _now: u64) -> Option<Action> {
        if self.notification_pending() {
            return None;
        }
        if self.notifications.preferences_view {
            if self.notification_focus_rect().contains(x, y)
                && let Some(p) = self.notification_preferences()
            {
                return Some(Action::NotificationControl(Control::Manage(
                    prefs::Command::Focus(!p.focus),
                )));
            }
            if self.notification_push_rect().contains(x, y)
                && let Some(p) = self.notification_preferences()
            {
                return Some(Action::NotificationControl(Control::Manage(
                    prefs::Command::Push(!p.push),
                )));
            }
            for i in self
                .notification_list_layout()
                .visible(self.notification_list_count(), self.list_scroll_offset())
            {
                let c = self.notification_list_channel(i);
                let original = if i == 0 {
                    self.notification_preferences()?.system_policy
                } else {
                    c?.policy
                };
                for option in 0..5 {
                    if self.notification_policy_button(i, option).contains(x, y) {
                        let mut p = original;
                        match option {
                            0 => p.enabled = !p.enabled,
                            1 => p.banner = !p.banner,
                            2 => p.sound = !p.sound,
                            3 => p.vibration = !p.vibration,
                            _ => p.on_lock = !p.on_lock,
                        }
                        return Some(Action::NotificationControl(Control::Manage(if i == 0 {
                            prefs::Command::SystemPolicy(p)
                        } else {
                            prefs::Command::SetPolicy(c?.key, p)
                        })));
                    }
                }
            }
        } else {
            for (i, origin) in [None, Some(Origin::System), Some(Origin::Application)]
                .into_iter()
                .enumerate()
            {
                if crate::Rect::new(28 + i as i32 * 112, 252, 104, 44).contains(x, y) {
                    return Some(Action::NotificationControl(Control::Inbox(origin)));
                }
            }
            if self.notification_preferences_rect().contains(x, y) {
                return Some(Action::NotificationControl(Control::Preferences));
            }
            if let Some(index) = self.notification_list_layout().index(
                self.notification_list_count(),
                self.list_scroll_offset(),
                x,
                y,
            ) {
                let e = self.notification_list_entry(index)?;
                let row = self
                    .notification_list_layout()
                    .row(index, self.list_scroll_offset());
                return if x >= row.x + row.w - 48 && !e.pinned {
                    Some(Action::NotificationControl(Control::Manage(
                        prefs::Command::Dismiss(e.token),
                    )))
                } else {
                    Some(Action::Notification(e.token))
                };
            }
        }
        None
    }
    pub fn notification_banner(&self, now: u64) -> Option<&Entry> {
        if self.session_covered() || self.power_visible() {
            return None;
        }
        let (token, _, until) = self.notifications.banner?;
        if now >= until {
            return None;
        }
        self.notifications
            .entries
            .iter()
            .flatten()
            .find(|e| e.token == token && e.private)
    }
    pub fn notification_banner_rect(&self) -> crate::Rect {
        crate::layout::desktop::column(crate::Rect::new(24, 88, crate::WIDTH as i32 - 48, 86), 680)
    }
    pub fn notification_banner_deadline(&self) -> Option<u64> {
        if self.session_covered() || self.power_visible() {
            return None;
        }
        let (_, start, until) = self.notifications.banner?;
        if self.reduced_motion {
            return (until > self.last_frame).then_some(until);
        }
        [start.saturating_add(220), until.saturating_sub(180), until]
            .into_iter()
            .filter(|d| *d > self.last_frame)
            .min()
    }
    pub fn notification_banner_progress(&self, now: u64) -> u8 {
        let Some((_, start, until)) = self.notifications.banner else {
            return 0;
        };
        if self.reduced_motion {
            return if now < until { 255 } else { 0 };
        }
        ((now.saturating_sub(start) * 255 / 220)
            .min(255)
            .min(until.saturating_sub(now) * 255 / 180)) as u8
    }
    pub fn notification_banner_animating(&self, now: u64) -> bool {
        !self.reduced_motion
            && !self.session_covered()
            && !self.power_visible()
            && self.notifications.banner.is_some_and(|(_, start, until)| {
                now < start.saturating_add(220) || now >= until.saturating_sub(180) && now < until
            })
    }
    pub fn notification_banner_needs_frame(&self, now: u64, last: u64, interval: u64) -> bool {
        self.notification_banner_deadline()
            .is_some_and(|d| last < d && now >= d)
            || self.notification_banner_animating(now)
                && now.saturating_sub(last) >= interval.max(1)
    }
    pub fn expire_notification_banner(&mut self, now: u64) {
        if self
            .notifications
            .banner
            .is_some_and(|(_, _, until)| now >= until)
        {
            self.notifications.banner = None;
            self.mark_dirty();
        }
    }
}

impl UiState {
    pub(crate) fn notification_count_origin(
        &self,
        origin: gen_app_contract::notifications::Origin,
    ) -> usize {
        self.notifications
            .entries
            .iter()
            .flatten()
            .filter(|entry| entry.origin() == origin)
            .count()
    }
    pub(crate) fn notification_origin(
        &self,
        origin: gen_app_contract::notifications::Origin,
    ) -> Option<&Entry> {
        self.notifications
            .entries
            .iter()
            .flatten()
            .find(|entry| entry.origin() == origin)
    }
    pub fn notification_summary_rect(&self, now: u64, slot: usize) -> crate::Rect {
        if slot > 1 {
            return crate::Rect::new(0, 0, 0, 0);
        }
        let l = self.launcher_layout(now);
        let top = l.clock.y + l.clock.h + 14;
        let available = l.search.y - 12 - top;
        let height = ((available - 8) / 2).clamp(0, 54);
        crate::layout::desktop::column(
            crate::Rect::new(
                52,
                top + slot as i32 * (height + 8),
                crate::WIDTH as i32 - 104,
                height,
            ),
            560,
        )
    }
    pub(crate) fn notification_summary_hit(&self, x: i32, y: i32, now: u64) -> Option<Action> {
        if self.modal.is_some()
            || self.screen != Screen::Home
            || self.search_visible()
            || self.session_covered()
        {
            return None;
        }
        for (slot, origin) in [
            gen_app_contract::notifications::Origin::System,
            gen_app_contract::notifications::Origin::Application,
        ]
        .into_iter()
        .enumerate()
        {
            if (self.notification_origin(origin).is_some()
                || origin == Origin::Application && self.push_pending_count() > 0)
                && self.notification_summary_rect(now, slot).contains(x, y)
            {
                return Some(Action::NotificationControl(Control::Inbox(Some(origin))));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn capacity_has_no_pixels_or_unbounded_owner() {
        let bytes = core::mem::size_of::<super::Notifications>();
        extern crate std;
        std::println!("Notification UI owner: {bytes} bytes");
        assert!(bytes <= 12 * 1024);
    }
}
