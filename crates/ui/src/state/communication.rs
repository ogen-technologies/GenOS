use super::*;
use gen_app_contract::{
    communication::{
        CallsPage, Command, ComposeTarget, ContactId, HistoryFilter, PreparedContact, Projection,
        Request, Route, Tab,
    },
    scene::AppEvent,
};
// Eight contact identities plus four root/editor routes and four Calls pages.
// No scene or private record is copied by this bounded presentation history.
const CONTENT_ROUTES: usize = gen_app_contract::communication::CONTACTS + 8;
pub(crate) struct Hub {
    pub parent: Option<workspace::LauncherReturn>,
    pub tab: Tab,
    pub selected: Option<u64>,
    pub projection: Projection,
    pub revision: u64,
    pub app_failed: bool,
    pub route: Route,
    pub motion: Option<crate::navigation::ContentMotion<Route, CONTENT_ROUTES>>,
    pub scroll: scroll::Scroll,
    scrolling: bool,
    pull_residue: i32,
    generation: u64,
    pending: bool,
    cancel: Option<u64>,
    command: Option<Command>,
    resume_owner: Option<Tab>,
    prefill: Option<(u64, PreparedContact)>,
    pull: Option<(i32, i32, u64)>,
    bottom_exit: bool,
    pub refresh: bool,
}
impl Hub {
    pub const fn new() -> Self {
        Self {
            parent: None,
            tab: Tab::Contacts,
            selected: None,
            projection: Projection::EMPTY,
            revision: 0,
            app_failed: false,
            route: Route::Contacts,
            motion: None,
            scroll: scroll::Scroll::new(),
            scrolling: false,
            pull_residue: 0,
            generation: 0,
            pending: false,
            cancel: None,
            command: None,
            resume_owner: None,
            prefill: None,
            pull: None,
            bottom_exit: false,
            refresh: false,
        }
    }
    pub(super) fn restore_route(&mut self, route: Route) {
        self.route = route;
        self.tab = route.tab();
        self.selected = match route {
            Route::Contact(id) => Some(id.get()),
            _ => None,
        };
    }
    pub fn clear(&mut self) {
        self.parent = None;
        self.projection.clear();
        self.revision = self.revision.wrapping_add(1);
        self.selected = None;
        self.route = Route::root(self.tab);
        self.app_failed = false;
        self.motion = None;
        self.scroll = scroll::Scroll::new();
        self.scrolling = false;
        self.pull_residue = 0;
        self.cancel_request();
        self.pull = None;
        self.bottom_exit = false;
        self.refresh = false;
    }
    pub(super) fn cancel_request(&mut self) {
        if self.pending {
            self.cancel = Some(self.generation);
        }
        self.pending = false;
        self.command = None;
        self.resume_owner = None;
        self.clear_prefill();
    }
    pub(super) fn defer_owner_resume(&mut self, tab: Tab) {
        self.cancel_request();
        self.resume_owner = Some(tab);
    }
    fn clear_prefill(&mut self) {
        if let Some((_, prepared)) = self.prefill.as_mut() {
            prepared.clear();
        }
        self.prefill = None;
        if let Some(prepared) = self.projection.prepared.as_mut() {
            prepared.clear();
        }
        self.projection.prepared = None;
    }
}
impl UiState {
    pub(crate) fn communication_tab_weights(&self, now: u64) -> [i32; 3] {
        let mut weights = [0; 3];
        let index = |tab| Tab::ALL.iter().position(|t| *t == tab).unwrap_or(0);
        if let Some(motion) = self.communication.motion.filter(|m| m.active(now)) {
            for layer in motion.layers(now).into_iter().flatten() {
                weights[index(layer.route.tab())] += layer.weight;
            }
        } else {
            weights[index(self.communication.tab)] = 1024;
        }
        weights
    }
    pub(super) fn communication_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        _shell: &Shell,
        now: u64,
    ) -> Option<Option<Effect>> {
        let active = self.modal == Some(Modal::Communication);
        if self.session_covered()
            || self.window_compositing()
            || self.screen.index().is_none()
            || (self.modal.is_some() && !active)
            || self.search_visible()
        {
            self.communication.pull = None;
            self.communication.bottom_exit = false;
            self.communication.scrolling = false;
            return None;
        }
        let observed = self.motion_time(now);
        let max = self.communication_scroll_max();
        if phase == Phase::Down {
            let l = self.launcher_layout(now);
            self.communication.bottom_exit = active
                && self.communication.route.owner().is_some()
                && layout::tasks::EDGE.contains(x, y);
            let eligible = if active {
                y >= layout::HEADER_HEIGHT
                    && (!self.keyboard.visible()
                        || y < crate::keyboard::layout::PANEL.y
                        || self.communication.bottom_exit)
            } else {
                !self.keyboard.visible()
                    && (l.communication.contains(x, y)
                        || self.screen == Screen::Home
                            && (l.communication_gesture.contains(x, y)
                                || self.open_task_layout(now).viewport.contains(x, y)))
            };
            self.communication.pull = eligible.then_some((x, y, observed));
            self.communication.scrolling = false;
            self.communication.pull_residue = 0;
            if eligible && active {
                self.communication.scroll.advance(now, max);
                self.communication.scroll.begin(y, observed);
                if self.shade.animating(now) {
                    self.shade
                        .begin_from(-y, self.shade.extent(now), !self.closing, observed);
                    self.closing = false;
                }
            }
            return None;
        }
        let (ox, oy, at) = self.communication.pull?;
        let dx = (x - ox).abs();
        let dy = y - oy;
        if self.communication.bottom_exit {
            if !self.shade.tracking() {
                if matches!(phase, Phase::Move | Phase::Up)
                    && -dy > workspace::APP_EXIT_SLOP
                    && -dy > dx
                {
                    self.save_window();
                    self.shade.begin_from(oy, self.shade.extent(now), true, at);
                    self.press = None;
                    self.clear_application_input();
                    self.keyboard.blur();
                } else {
                    if matches!(phase, Phase::Up | Phase::Cancel) || dy > 14 || dx > 14 {
                        self.communication.pull = None;
                        self.communication.bottom_exit = false;
                    }
                    return None;
                }
            }
            if phase != Phase::Cancel {
                self.shade.track(y, observed);
            }
            self.mark_dirty();
            if phase == Phase::Up && -dy >= workspace::APP_EXIT_MIN_LIFT {
                self.dismiss_communication(now);
            } else if matches!(phase, Phase::Up | Phase::Cancel) {
                self.shade.settle(true, now, self.reduced_motion);
                self.closing = false;
            }
            if matches!(phase, Phase::Up | Phase::Cancel) {
                self.communication.pull = None;
                self.communication.bottom_exit = false;
                self.press = None;
            }
            return Some(None);
        }
        if active && self.shade.tracking() {
            if phase != Phase::Cancel {
                self.shade.track(-y, observed);
            }
            self.mark_dirty();
            if matches!(phase, Phase::Up | Phase::Cancel) {
                self.release_controls(now, phase == Phase::Cancel);
                self.communication.pull = None;
                self.press = None;
            }
            return Some(None);
        }
        if !active && matches!(phase, Phase::Move | Phase::Up) && dy < -14 && dy.abs() * 5 > dx * 6
        {
            // The Home task strip shares this lower area: upward movement
            // opens Communication, horizontal movement scrolls the strip and
            // downward movement captures one task. Only the winner retains
            // its pointer state; a later reversal cannot claim it twice.
            self.cancel_open_task_gesture(now);
            let effect = self.open_communication(self.communication.tab, now);
            self.communication.pull = Some((ox, oy, at));
            // Opening a route can immediately settle its shade under reduced
            // motion. The gesture still starts at the closed, visible pose.
            self.shade.begin_from(-oy, 0, false, at);
            self.shade.track(-y, observed);
            self.closing = false;
            self.press = None;
            self.mark_dirty();
            if phase == Phase::Up {
                self.release_controls(now, false);
                self.communication.pull = None;
            }
            return Some(effect);
        }
        if active
            && matches!(phase, Phase::Move | Phase::Up)
            && (self.communication.scrolling || dy.abs() > 14 && dy.abs() * 5 > dx * 6)
        {
            self.press = None;
            if self.keyboard.visible() {
                self.clear_application_input();
                self.keyboard.hide(now, self.reduced_motion);
                self.communication.pull = None;
                self.mark_dirty();
                return Some(None);
            }
            self.communication.scrolling = true;
            let residual = self.communication.scroll.track_residual(y, observed, max);
            if residual > 0 {
                self.communication.pull_residue =
                    self.communication.pull_residue.saturating_add(residual);
            } else if self.communication.scroll.offset() > 0 || residual < 0 {
                self.communication.pull_residue = 0;
            }
            if self.communication.pull_residue > 14 && dy > 0 {
                self.save_window();
                self.shade.begin_from(
                    -y + self.communication.pull_residue,
                    self.shade.extent(now),
                    true,
                    observed,
                );
                self.shade.track(-y, observed);
                self.clear_application_input();
                self.communication.scrolling = false;
                if phase == Phase::Up {
                    self.release_controls(now, false);
                }
            } else if phase == Phase::Up {
                self.communication.scroll.release_sampled(
                    observed,
                    now,
                    self.reduced_motion,
                    false,
                    max,
                );
            }
            self.mark_dirty();
            if phase == Phase::Up {
                self.communication.pull = None;
            }
            return Some(None);
        }
        if matches!(phase, Phase::Up | Phase::Cancel) || dx > 14 || !active && dy > 14 {
            let claimed = self.communication.scrolling;
            if claimed {
                self.communication.scroll.release_sampled(
                    observed,
                    now,
                    self.reduced_motion,
                    true,
                    max,
                );
                self.press = None;
            }
            self.communication.pull = None;
            self.communication.scrolling = false;
            if claimed {
                return Some(None);
            }
        }
        None
    }
    pub fn communication_route(&self) -> Route {
        self.communication.route
    }
    pub(crate) fn communication_body(&self, now: u64) -> crate::Rect {
        self.launcher_layout(now).communication_body()
    }
    pub fn communication_app_area(&self, now: u64) -> crate::Rect {
        self.communication_app_area_for(self.communication.route, now)
    }
    pub(crate) fn communication_app_area_for(&self, route: Route, now: u64) -> crate::Rect {
        let mut body = self.communication_body(now);
        if route.tab() == Tab::Calls {
            body.y += 48;
            body.h = (body.h - 48).max(0);
        }
        body
    }
    pub(crate) fn communication_layout_for(
        &self,
        route: Route,
        now: u64,
    ) -> layout::application::AppLayout {
        let scene = if route == self.communication.route {
            self.app_scene.as_ref()
        } else {
            route
                .owner()
                .and_then(|tab| self.workspace.preview(tab.application()))
        };
        self.communication_scene_layout(route, scene, now)
    }
    pub(crate) fn communication_scene_layout(
        &self,
        route: Route,
        scene: Option<&gen_app_contract::scene::AppScene>,
        now: u64,
    ) -> layout::application::AppLayout {
        let mut body = self.communication_app_area_for(route, now);
        let header = (matches!(route, Route::ManageContacts | Route::ComposeMessage)
            || scene.is_some_and(|s| s.chrome.can_go_back))
        .then_some(crate::Rect::new(body.x, body.y, body.w, 56));
        if header.is_some() {
            body.y += 56;
            body.h = (body.h - 56).max(0);
        }
        // Search inserts a row above the composition. Translate its native
        // layout intact and clip the lower edge instead of moving bottom
        // anchors into the number field while the old content fades out.
        body.h += self.launcher_layout(now).search_inset;
        if route == Route::ManageContacts {
            body.h = body.h.max(640);
        }
        let mut layout = layout::application::AppLayout::in_content(body);
        layout.titlebar = header;
        layout
    }
    pub(crate) fn communication_scroll_max(&self) -> i32 {
        if crate::views::communication_history::filter(self.communication.route).is_some() {
            return crate::views::communication_history::scroll_max(self, self.last_frame);
        }
        if self.communication.route == Route::ManageContacts {
            (640 + 56 - self.communication_app_area(self.last_frame).h).max(0)
        } else {
            0
        }
    }
    pub(crate) fn communication_scroll_offset(&self) -> i32 {
        self.communication.scroll.offset()
    }
    pub(super) fn advance_communication(&mut self, now: u64) {
        let max = self.communication_scroll_max();
        let changed = self.communication.scroll.animating(self.last_frame)
            || self
                .communication
                .motion
                .is_some_and(|m| m.active(self.last_frame));
        self.communication.scroll.advance(now, max);
        if changed {
            self.mark_dirty();
        }
        if self.communication.motion.is_some_and(|m| !m.active(now)) {
            self.communication.motion = None;
        }
    }
    pub(super) fn change_communication_route(&mut self, route: Route, now: u64) {
        let previous = self.communication.route;
        if previous != route {
            self.save_window();
            self.communication.cancel_request();
            self.clear_application_input();
            self.keyboard.blur();
            self.communication.scroll = scroll::Scroll::new();
            self.communication.scrolling = false;
            let spec = self.navigation_spec();
            if self.modal == Some(Modal::Communication)
                && !self.reduced_motion
                && spec.animation != crate::navigation::Animation::None
            {
                let continued = self
                    .communication
                    .motion
                    .as_mut()
                    .filter(|m| m.active(now))
                    .is_some_and(|m| m.retarget(route, now));
                if !continued {
                    self.communication.motion = Some(crate::navigation::ContentMotion::new(
                        previous,
                        route,
                        crate::navigation::Spec::new(spec.animation, spec.duration_ms().min(220)),
                        now,
                    ));
                }
            } else {
                self.communication.motion = None;
            }
        }
        self.communication.route = route;
        if previous.owner() != route.owner() {
            self.clear_window_scene();
            if let Some(tab) = route.owner() {
                self.restore_task_scene(tab.application());
                if let Some(scene) = self.app_scene.as_ref() {
                    let offset = self
                        .native_routes
                        .scroll(tab.application(), scene.navigation.route);
                    self.communication
                        .scroll
                        .set_offset(offset, self.communication_scroll_max());
                }
            }
        }
        self.communication.tab = route.tab();
        self.communication.selected = match route {
            Route::Contact(id) => Some(id.get()),
            _ => None,
        };
        self.communication.app_failed = false;
        self.mark_dirty();
    }
    pub(super) fn open_communication(&mut self, tab: Tab, now: u64) -> Option<Effect> {
        self.open_communication_route(Route::root(tab), now)
    }
    pub(super) fn open_communication_route(&mut self, route: Route, now: u64) -> Option<Effect> {
        if self.session_covered() || self.screen.index().is_none() {
            return None;
        }
        let requested_entry = match route {
            Route::Conversation { anchor } => Some((HistoryFilter::Messages, anchor)),
            Route::HistoryEntry { filter, id } => Some((filter, id)),
            _ => None,
        };
        if let Some((filter, id)) = requested_entry
            && !self
                .communication
                .projection
                .history
                .as_ref()
                .is_some_and(|page| {
                    page.filter == filter
                        && page
                            .entries
                            .iter()
                            .flatten()
                            .any(|entry| entry.id.value == id)
                        || page.conversation.is_some_and(|anchor| anchor.value == id)
                })
        {
            return None;
        }
        self.save_window();
        if self.modal != Some(Modal::Communication) {
            self.communication.parent = Some(self.launcher_return());
        }
        self.communication.cancel_request();
        self.clear_application_input();
        self.change_communication_route(route, now);
        if self.modal != Some(Modal::Communication) {
            self.open(Modal::Communication, now);
        } else if self.closing {
            self.shade.settle(true, now, self.reduced_motion);
            self.closing = false;
        }
        self.launcher.reset();
        self.search.cancel();
        self.set_search_context_for_current_space();
        self.keyboard.blur();
        self.mark_dirty();
        if let Some(tab) = route.owner() {
            self.communication.refresh = true;
            return self.launch_communication_owner(tab, now);
        }
        self.request_communication(self.communication_refresh_command())
    }
    fn communication_refresh_command(&self) -> Command {
        match self.communication.route {
            Route::Conversation { anchor } => self
                .communication
                .projection
                .history
                .as_ref()
                .and_then(|p| {
                    p.conversation.filter(|id| id.value == anchor).or_else(|| {
                        p.entries
                            .iter()
                            .flatten()
                            .find(|e| e.id.value == anchor)
                            .map(|e| e.id)
                    })
                })
                .map_or(
                    Command::History {
                        filter: HistoryFilter::Messages,
                        cursor: None,
                    },
                    |anchor| Command::OpenConversation { anchor },
                ),
            Route::Messages => Command::History {
                filter: HistoryFilter::Messages,
                cursor: None,
            },
            Route::Calls(CallsPage::History(filter)) => Command::History {
                filter: HistoryFilter::Calls(filter),
                cursor: None,
            },
            Route::HistoryEntry { filter, id } => self
                .communication
                .projection
                .history
                .as_ref()
                .and_then(|page| {
                    page.entries
                        .iter()
                        .flatten()
                        .find(|entry| entry.id.value == id)
                })
                .map_or(
                    Command::History {
                        filter,
                        cursor: None,
                    },
                    |entry| Command::OpenHistory {
                        id: entry.id,
                        filter,
                    },
                ),
            _ => Command::Refresh,
        }
    }
    pub(super) fn request_mms(
        &mut self,
        command: gen_app_contract::communication::MmsCommand,
    ) -> Option<Effect> {
        use gen_app_contract::communication::MmsCommand as M;
        if self.communication.pending || self.session_covered() {
            return None;
        }
        let detail = self.communication.projection.mms.as_ref()?;
        if !detail.valid()
            || command.id() != detail.id
            || self.communication.route
                != (Route::HistoryEntry {
                    filter: HistoryFilter::Messages,
                    id: detail.id.value,
                })
        {
            return None;
        }
        match command {
            M::Retrieve { revision, .. } if revision == detail.revision && detail.can_retrieve => {}
            M::ReadPart {
                revision,
                part,
                offset,
                ..
            } if revision == detail.revision
                && detail
                    .parts
                    .iter()
                    .flatten()
                    .any(|p| p.index == part && p.text_preview && offset <= p.bytes) => {}
            M::ClosePart { .. } if detail.preview.is_some() => {}
            _ => return None,
        }
        self.communication.scroll = scroll::Scroll::new();
        self.request_communication(command.command())
    }
    pub(super) fn request_history_page(&mut self, next: bool) -> Option<Effect> {
        if self.communication.pending {
            return None;
        }
        let filter = match self.communication_refresh_command() {
            Command::OpenConversation { .. } | Command::OpenHistory { .. } if !next => {
                return self.request_communication(self.communication_refresh_command());
            }
            Command::OpenConversation { .. } => HistoryFilter::Messages,
            Command::History { filter, .. } => filter,
            _ => return None,
        };
        let cursor = if next {
            Some(
                self.communication
                    .projection
                    .history
                    .as_ref()
                    .filter(|page| page.filter == filter)?
                    .next?,
            )
        } else {
            None
        };
        self.communication.scroll = scroll::Scroll::new();
        self.request_communication(Command::History { filter, cursor })
    }
    pub(super) fn dismiss_communication(&mut self, now: u64) {
        self.save_window();
        self.communication.cancel_request();
        self.clear_application_input();
        self.keyboard.blur();
        self.press = None;
        self.drag = None;
        self.shade.settle(false, now, self.reduced_motion);
        self.closing = true;
        self.mark_dirty();
        self.finish_controls(now);
    }
    pub(super) fn finish_communication(&mut self, now: u64) {
        let parent = self.communication.parent;
        self.communication.clear();
        if let Some(parent) = parent {
            self.restore_launcher(parent, now);
            return;
        }
        self.navigate(Screen::Home, now);
        self.navigation.clear();
        self.pager = pager::Pager::new();
        self.route_motion = None;
        self.motion_until = now;
    }
    /// Resume the native scene without replacing the current launcher background.
    pub(super) fn restore_communication_owner(&mut self, tab: Tab, now: u64) {
        let mounted = self.modal == Some(Modal::Communication);
        self.communication.cancel_request();
        self.clear_application_input();
        self.modal = Some(Modal::Communication);
        self.closing = false;
        self.change_communication_route(Route::native(tab), now);
        self.communication.app_failed = false;
        self.communication.refresh = true;
        self.launcher.reset();
        self.search.cancel();
        self.set_search_context_for_current_space();
        self.keyboard.blur();
        if !mounted {
            self.shade.settle(true, now, true);
        }
        self.motion_until = now;
        self.mark_dirty();
    }
    pub(super) fn communication_owner_failed(&mut self) {
        self.communication.app_failed = true;
        self.communication.cancel_request();
        self.clear_application_input();
        self.keyboard.blur();
        self.mark_dirty();
    }
    pub(super) fn prepare_communication_contact(
        &mut self,
        id: ContactId,
        target: ComposeTarget,
    ) -> Option<Effect> {
        if !self.communication.projection.available
            || self.communication.projection.contacts_error.is_some()
            || !self
                .communication
                .projection
                .contacts
                .iter()
                .flatten()
                .any(|c| c.id == id.get())
        {
            return None;
        }
        self.communication.clear_prefill();
        self.request_communication(Command::PrepareContact { id, target })
    }
    pub(super) fn request_communication(&mut self, command: Command) -> Option<Effect> {
        if self.modal != Some(Modal::Communication) || self.session_covered() || self.closing {
            return None;
        }
        self.communication.generation = self.communication.generation.checked_add(1)?;
        self.communication.pending = true;
        self.communication.command = Some(command);
        self.communication.refresh = false;
        Some(Effect::Communication(Request {
            generation: self.communication.generation,
            command,
        }))
    }
    pub fn take_communication_request(&mut self) -> Option<Effect> {
        if let Some(generation) = self.communication.cancel.take() {
            return Some(Effect::Communication(Request {
                generation,
                command: Command::CancelPending { generation },
            }));
        }
        if self.modal != Some(Modal::Communication) || self.session_covered() || self.closing {
            return None;
        }
        if let Some(tab) = self.communication.resume_owner.take() {
            return self.launch_communication_owner(tab, self.last_frame);
        }
        if self.communication.projection.prepared.is_some() && self.shade.tracking() {
            return None;
        }
        if let Some(prepared) = self.communication.projection.prepared.take() {
            let effect = match prepared.target {
                ComposeTarget::Phone => {
                    self.launch_communication_owner(Tab::Calls, self.last_frame)
                }
                ComposeTarget::Message => {
                    self.launch_communication_owner(Tab::Messages, self.last_frame)
                }
            };
            if let Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open {
                request, ..
            })) = effect
            {
                self.communication.prefill = Some((request, prepared));
            }
            return effect;
        }
        if self.communication.refresh {
            self.request_communication(self.communication_refresh_command())
        } else {
            None
        }
    }
    /// Retry cancellation when the host's bounded service queue was full. The
    /// exact generation can never cancel a newer presentation request.
    pub fn defer_communication_cancel(&mut self, generation: u64) {
        if generation != 0 && generation <= self.communication.generation {
            self.communication.cancel = Some(
                self.communication
                    .cancel
                    .map_or(generation, |old| old.max(generation)),
            );
        }
    }
    pub fn communication_loading(&self) -> bool {
        self.communication.pending
    }
    pub fn complete_communication(&mut self, generation: u64, projection: Projection) -> bool {
        if self.modal != Some(Modal::Communication)
            || self.session_covered()
            || self.closing
            || !self.communication.pending
            || generation != self.communication.generation
        {
            return false;
        }
        if let Some(page) = projection.history.as_ref() {
            if !page.valid() {
                return false;
            }
            match self.communication.command {
                Some(Command::History { filter, cursor })
                    if filter == page.filter
                        && !page.detail
                        && page.conversation
                            == cursor.and_then(|_| {
                                self.communication
                                    .projection
                                    .history
                                    .as_ref()
                                    .and_then(|previous| previous.conversation)
                            }) => {}
                Some(Command::OpenConversation { anchor }) if page.conversation == Some(anchor) => {
                }
                Some(Command::OpenNotification(target))
                    if match target {
                        gen_app_contract::notifications::Target::Conversation {
                            conversation,
                            subscription,
                        } => page.conversation.is_some_and(|id| id.value == conversation)
                            || page.detail && page.entries.iter().flatten().any(|e| e.id.value == conversation && e.subscription == subscription && matches!(e.kind,gen_app_contract::communication::HistoryKind::IncomingMms | gen_app_contract::communication::HistoryKind::OutgoingMms)),
                        gen_app_contract::notifications::Target::CallHistory {
                            subscription,
                            entry,
                        } => {
                            page.detail
                                && page
                                    .entries
                                    .iter()
                                    .flatten()
                                    .any(|e| e.id.value == entry && e.subscription == subscription)
                        }
                        _ => false,
                    } => {}
                Some(Command::ReadMmsPart {id,..} | Command::CloseMmsPart {id} | Command::RetrieveMms {id,..})
                    if page.filter == HistoryFilter::Messages && page.detail
                        && page.entries.iter().flatten().any(|entry| entry.id == id) => {},
                Some(Command::OpenHistory { id, filter })
                    if filter == page.filter
                        && page.detail
                        && (page.error.is_some()
                            || page.entries.iter().flatten().any(|entry| entry.id == id)) => {}
                _ => return false,
            }
        } else if matches!(
            self.communication.command,
            Some(
                Command::History { .. }
                    | Command::OpenHistory { .. }
                    | Command::OpenConversation { .. }
                    | Command::OpenNotification(_)
                    | Command::ReadMmsPart { .. }
                    | Command::CloseMmsPart { .. }
                    | Command::RetrieveMms { .. }
            )
        ) && projection.error.is_none()
        {
            return false;
        }
        if projection.error.is_none()
            && projection.history.as_ref().is_some_and(|page| {
                page.detail
                    && page.entries.iter().flatten().any(|e| {
                        matches!(
                            e.kind,
                            gen_app_contract::communication::HistoryKind::IncomingMms
                                | gen_app_contract::communication::HistoryKind::OutgoingMms
                        )
                    })
            })
            && projection.mms.is_none()
        {
            return false;
        }
        if let Some(detail) = projection.mms.as_ref() {
            if !detail.valid()
                || !projection.history.as_ref().is_some_and(|page| {
                    page.detail
                        && page.filter == HistoryFilter::Messages
                        && page.entries.iter().flatten().any(|entry| {
                            entry.id == detail.id
                                && matches!(
                                    entry.kind,
                                    gen_app_contract::communication::HistoryKind::IncomingMms
                                        | gen_app_contract::communication::HistoryKind::OutgoingMms
                                )
                        })
                })
            {
                return false;
            }
            if let Some(Command::ReadMmsPart {
                id,
                revision,
                part,
                offset,
            }) = self.communication.command
                && (id != detail.id
                    || revision != detail.revision
                    || !detail
                        .preview
                        .as_ref()
                        .is_some_and(|p| p.part == part && p.offset == offset))
            {
                return false;
            }
        }
        if let Some(prepared) = projection.prepared
            && self.communication.command
                != Some(Command::PrepareContact {
                    id: prepared.id,
                    target: prepared.target,
                })
        {
            return false;
        }
        let route = if matches!(
            self.communication.command,
            Some(Command::OpenNotification(_))
        ) {
            projection.history.as_ref().and_then(|p| {
                p.conversation
                    .map(|id| Route::Conversation { anchor: id.value })
                    .or_else(|| {
                        p.entries
                            .iter()
                            .flatten()
                            .next()
                            .map(|e| Route::HistoryEntry {
                                filter: p.filter,
                                id: e.id.value,
                            })
                    })
            })
        } else {
            None
        };
        self.communication.projection = projection;
        if let Some(route) = route {
            self.change_communication_route(route, self.last_frame);
        }
        self.communication.revision = self.communication.revision.wrapping_add(1);
        self.communication.pending = false;
        self.communication.command = None;
        if self.communication.selected.is_some_and(|id| {
            !self
                .communication
                .projection
                .contacts
                .iter()
                .flatten()
                .any(|contact| contact.id == id)
        }) {
            self.change_communication_route(Route::Contacts, self.last_frame);
        }
        self.system_changed();
        true
    }
    pub(super) fn take_communication_prefill(&mut self) -> Option<(AppId, AppEvent)> {
        let (request, prepared) = self.communication.prefill?;
        let id = prepared.target.application();
        if self.presented_app().is_none_or(|app| app.id != id)
            || self
                .workspace
                .task(id)
                .is_none_or(|task| task.request != request)
        {
            self.communication.clear_prefill();
            return None;
        }
        if !self.workspace.task(id)?.ready {
            return None;
        }
        let text = gen_app_contract::Text::new(prepared.number.as_str()).ok()?;
        self.communication.clear_prefill();
        Some((id, AppEvent::TextChanged(1, text)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::boxed::Box;
    #[test]
    fn content_history_has_a_fixed_metadata_budget_without_retained_pixels() {
        extern crate std;
        let bytes =
            core::mem::size_of::<Option<crate::navigation::ContentMotion<Route, CONTENT_ROUTES>>>();
        let parent_bytes = core::mem::size_of::<Option<super::super::workspace::LauncherReturn>>();
        std::println!(
            "Communication content history={bytes} B; parent={parent_bytes} B; UiState={} B",
            core::mem::size_of::<UiState>()
        );
        assert!(
            parent_bytes <= 256,
            "one public return context, no scene or pixels"
        );
        assert!(
            bytes <= 640,
            "sixteen identities, poses and one shared clock"
        );
    }

    #[test]
    fn closing_keeps_projection_until_the_final_frame_but_revocation_erases_immediately() {
        let mut ui = Box::new(UiState::new());
        let Some(Effect::Communication(request)) = ui.open_communication(Tab::Contacts, 1000)
        else {
            panic!("refresh")
        };
        let mut projection = Projection::EMPTY;
        projection.available = true;
        projection.draft = gen_app_contract::Text::literal("Private projection");
        assert!(ui.complete_communication(request.generation, projection.clone()));
        ui.advance(1600);
        ui.dismiss_communication(1700);
        assert_eq!(
            ui.communication.projection.draft.as_str(),
            "Private projection"
        );
        assert!(!ui.complete_communication(request.generation, Projection::EMPTY));
        ui.advance(2200);
        assert_eq!(ui.modal, None);
        assert!(ui.communication.projection.draft.is_empty());
        let Some(Effect::Communication(request)) = ui.open_communication(Tab::Contacts, 2300)
        else {
            panic!("refresh")
        };
        assert!(ui.complete_communication(request.generation, projection));
        ui.revoke_private_content(2310);
        assert!(ui.communication.projection.draft.is_empty());
    }
}
