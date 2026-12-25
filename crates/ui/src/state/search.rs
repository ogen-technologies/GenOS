//! Context-owned bounded queries and local identities. No service runs here.
use super::*;
use crate::search_layout::{LocalTarget, RESULT_CAPACITY, SearchLayout, Selection};
use gen_app_contract::communication::Tab;
use gen_desktop::search::{
    Mode as SearchMode, Request, RequestId, Response, SearchContext, Status, Target,
};

#[derive(Clone, Copy, Eq, PartialEq)]
struct ProjectionKey {
    token: Option<u64>,
    context: SearchContext,
    mode: SearchMode,
    catalog: u64,
    desktop: u64,
    communication: u64,
    language: gen_system::locale::Language,
    covered: bool,
    cursor: usize,
}
#[derive(Clone, Copy)]
struct WidgetMetadata {
    field: Field,
    label: gen_app_contract::Text<64>,
    owner: gen_app_contract::Text<48>,
}
/// At most 64 applications plus 12 placed widgets. Labels are borrowed from
/// their existing owner; only the 12 public widget declarations are projected.
pub(crate) struct LocalProjection {
    key: Option<ProjectionKey>,
    pub(super) revision: u64,
    pub(super) tag_choices:
        [Option<gen_desktop::widgets::tags::Reference>; gen_desktop::widgets::tags::COMPLETIONS],
    items: [Option<LocalTarget>; RESULT_CAPACITY],
    count: usize,
    metadata_key: Option<(u64, u64)>,
    metadata: [Option<WidgetMetadata>; gen_desktop::widgets::CAPACITY],
    pointer: Option<bool>,
    saved_scroll: Option<(SearchContext, i32)>,
}
impl LocalProjection {
    pub const fn new() -> Self {
        Self {
            key: None,
            revision: 0,
            tag_choices: [None; gen_desktop::widgets::tags::COMPLETIONS],
            items: [None; RESULT_CAPACITY],
            count: 0,
            metadata_key: None,
            metadata: [None; gen_desktop::widgets::CAPACITY],
            pointer: None,
            saved_scroll: None,
        }
    }
}
impl UiState {
    /// The launcher's authoritative query. `query()` exposes the active input,
    /// which can instead belong to an editor covering these retained results.
    pub(crate) fn search_query(&self) -> &Query {
        self.search.query()
    }
    pub fn handedness(&self) -> gen_desktop::Handedness {
        self.desktop.handedness()
    }
    pub(crate) fn set_handedness(&mut self, handedness: gen_desktop::Handedness, now: u64) {
        if self.handedness() == handedness {
            return;
        }
        self.desktop.set_handedness(handedness);
        self.launcher.mirror_search_origin();
        for task in self.workspace.tasks.iter_mut().flatten() {
            task.origin =
                crate::launcher_space::physical_rect(task.origin, gen_desktop::Handedness::Left);
        }
        self.local_search.pointer = None;
        self.cancel_open_task_gesture(now);
        if let Some(source) = self.controls_source.as_mut() {
            *source = source.with_handedness(handedness);
        }
        self.mirror_controls_source(handedness);
        self.workspace.gesture = None;
        self.workspace.motion = None;
        self.back_gesture = None;
        self.native_routes.cancel_motion();
        self.invalidate();
    }
    pub fn search_visible(&self) -> bool {
        self.screen.index().is_some()
            && (matches!(self.modal, None | Some(Modal::Communication))
                || (layout::desktop::ENABLED && self.modal == Some(Modal::Controls)))
            && self.launcher.searching()
    }
    pub fn search_active(&self) -> bool {
        self.search_visible() && !self.launcher.closing()
    }
    /// Opening the field is not a filter. The two side workspaces keep their
    /// original content (and scroll owner) until a meaningful query is entered.
    fn search_preserves_source(&self) -> bool {
        matches!(
            self.search.context(),
            SearchContext::Applications(_) | SearchContext::Widgets
        ) && self.search_query().as_str().trim().is_empty()
    }
    pub(crate) fn search_replaces_content(&self) -> bool {
        self.home_search_visible() && !self.search_preserves_source()
    }
    fn search_owns(&self, layout: SearchLayout, x: i32, y: i32) -> bool {
        layout.field.contains(x, y)
            || (self.search_replaces_content() && layout.results.contains(x, y))
            || (self.search_context() == SearchContext::Widgets
                && (0..gen_desktop::widgets::tags::COMPLETIONS).any(|i| {
                    self.widget_tag_choice(i, crate::search_layout::TagScope::Search)
                        .is_some()
                        && layout.tag_completion(i).contains(x, y)
                }))
    }
    pub(crate) fn home_search_visible(&self) -> bool {
        self.search_visible()
            || (self.window_compositing()
                && self.launcher_return().destination.screen.index().is_some()
                && self.launcher_return().destination.search
                && self.launcher_return().destination.search_token == self.search.token()
                && self.search.token().is_some())
            || (self.screen.index().is_some()
                && self.modal.is_some()
                && self.navigation.peek().is_some_and(|d| {
                    d.search && d.search_token.is_some() && d.search_token == self.search.token()
                }))
    }
    pub fn search_mode(&self) -> SearchMode {
        self.search.mode()
    }
    pub fn search_status(&self) -> Status {
        self.search.status()
    }
    pub fn search_context(&self) -> SearchContext {
        self.search.context()
    }
    pub fn search_layout(&self, now: u64) -> SearchLayout {
        self.search_layout_for(self.launcher_layout(now), now)
    }
    pub(crate) fn search_layout_for(
        &self,
        launcher: crate::launcher_space::LauncherLayout,
        now: u64,
    ) -> SearchLayout {
        let origin = self.launcher.search_origin().unwrap_or(launcher.search);
        let projection = if layout::desktop::ENABLED {
            SearchLayout::for_desktop(
                self.search.context(),
                self.desktop_header_search(now),
                launcher,
            )
        } else {
            SearchLayout::for_launcher(
                self.search.context(),
                origin,
                if self.modal == Some(Modal::Controls) {
                    launcher.search_progress
                } else if self.search_visible() {
                    self.search_progress(now)
                } else {
                    1024
                },
                launcher,
            )
        };
        projection
            .with_scroll(self.search_scroll_offset())
            .with_result_bottom(
                crate::HEIGHT as i32
                    - crate::keyboard::layout::PANEL.h * self.keyboard.progress(now) / 1024
                    - 12,
            )
    }
    pub fn search_scroll_offset(&self) -> i32 {
        match self.search.context() {
            SearchContext::Widgets => self.widget_scroll.offset(),
            _ => self.app_scroll.offset(),
        }
    }
    /// The outgoing grid keeps its pre-search scroll while result scrolling
    /// borrows the live Scroll owner. This avoids a first-frame jump to row 0.
    pub(crate) fn search_source_scroll(&self) -> Option<i32> {
        self.home_search_visible()
            .then_some(self.local_search.saved_scroll)
            .flatten()
            .filter(|(context, _)| *context == self.search.context())
            .map(|(_, offset)| offset)
    }
    pub(crate) fn search_scroll_max(&self) -> i32 {
        self.search_layout(self.last_frame)
            .max_scroll(self.local_search_count())
    }
    fn search_scroll_mut(&mut self) -> &mut scroll::Scroll {
        match self.search.context() {
            SearchContext::Widgets => &mut self.widget_scroll,
            _ => &mut self.app_scroll,
        }
    }
    pub(crate) fn search_scroll_animating(&self, now: u64) -> bool {
        self.search_visible()
            && match self.search.context() {
                SearchContext::Widgets => self.widget_scroll.animating(now),
                _ => self.app_scroll.animating(now),
            }
    }
    /// Search owns only its live field and clipped results. It borrows the
    /// existing list scroll and pointer evidence, including sampled inertia.
    pub(super) fn search_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        shell: &Shell,
        now: u64,
    ) -> Option<Option<Effect>> {
        if !self.search_active() {
            self.local_search.pointer = None;
            return None;
        }
        let l = self.search_layout(now);
        let observed = self.motion_time(now);
        if phase == Phase::Down {
            self.local_search.pointer = None;
            if !self.search_owns(l, x, y) {
                return None;
            }
            let results = self.search_replaces_content() && l.results.contains(x, y);
            let moving = results && self.search_scroll_animating(now);
            if results {
                self.search_scroll_mut().begin(y, observed);
            }
            self.local_search.pointer = Some(results);
            self.press = Some(Press {
                slider_origin: 0,
                action: if moving {
                    None
                } else {
                    layout::hit_at(self, shell, x, y, now)
                },
                x,
                y,
                last_x: x,
                last_y: y,
                sampled: observed,
                observed_start: observed,
                velocity_x: 0,
                motion_x: motion::History::new(x, observed),
                pan_origin: 0,
                resumed: false,
                started: now,
                moved: moving,
                axis: Axis::Pending,
                held: false,
            });
            self.mark_dirty();
            return Some(None);
        }
        let results = self.local_search.pointer?;
        let Some(mut p) = self.press else {
            self.local_search.pointer = None;
            return Some(None);
        };
        let max = self.search_scroll_max();
        let reduced = self.reduced_motion;
        if phase == Phase::Cancel {
            self.search_scroll_mut()
                .release_sampled(observed, now, reduced, true, max);
            self.local_search.pointer = None;
            self.press = None;
            self.mark_dirty();
            return Some(None);
        }
        let dx = x.saturating_sub(p.x).unsigned_abs();
        let dy = y.saturating_sub(p.y).unsigned_abs();
        if dx > 14 || dy > 14 {
            p.moved = true;
            if results && p.axis == Axis::Pending && dy * 5 > dx * 6 {
                p.axis = Axis::Vertical;
            }
        }
        if results && p.axis == Axis::Vertical {
            self.search_scroll_mut().track(y, observed, max);
        }
        p.last_x = x;
        p.last_y = y;
        self.press = Some(p);
        if phase == Phase::Move {
            self.begin_hold(now);
            self.mark_dirty();
            return Some(None);
        }
        self.local_search.pointer = None;
        self.press = None;
        self.mark_dirty();
        if p.axis == Axis::Vertical {
            self.search_scroll_mut()
                .release_sampled(observed, now, reduced, false, max);
            return Some(None);
        }
        if p.moved || p.held {
            return Some(None);
        }
        let action = p.action;
        let released = layout::hit_at(self, shell, x, y, now);
        if released == action
            || matches!(
                (action, released),
                (Some(Action::FocusSearch(_)), Some(Action::FocusSearch(_)))
            )
        {
            Some(released.and_then(|action| self.activate(action, now)))
        } else {
            Some(None)
        }
    }
    pub(crate) fn page_gesture_origin(&self, x: i32, y: i32, now: u64) -> bool {
        !layout::desktop::ENABLED
            && (!self.search_visible() || !self.search_owns(self.search_layout(now), x, y))
    }
    pub(crate) fn set_search_context_for_current_space(&mut self) {
        let context = if layout::desktop::ENABLED && self.modal == Some(Modal::Controls) {
            SearchContext::Widgets
        } else if self.modal == Some(Modal::Communication) {
            SearchContext::Communication(self.communication.tab)
        } else {
            match self.screen {
                Screen::Applications => SearchContext::Applications(self.library_level()),
                Screen::Widgets => SearchContext::Widgets,
                _ => SearchContext::Home,
            }
        };
        if context != self.search.context() {
            self.local_search.saved_scroll = None;
        }
        self.search.set_context(context);
        if context == SearchContext::Widgets {
            self.search.set_mode(SearchMode::Simple);
        }
        self.refresh_local_search();
    }
    pub fn open_search(&mut self, now: u64) {
        if self.modal == Some(Modal::Unlock) || self.session_covered() {
            return;
        }
        if layout::desktop::ENABLED {
            self.dismiss_desktop_feedback();
        }
        if self.search_active() {
            self.focus_search(now, None);
            return;
        }
        if self.screen.index().is_none()
            || (self.modal.is_some()
                && self.modal != Some(Modal::Communication)
                && !(layout::desktop::ENABLED && self.modal == Some(Modal::Controls)))
            || self.window_compositing()
        {
            self.navigate(Screen::Home, now);
        }
        let origin = self.launcher_layout(now).search;
        if self.editing() {
            self.end_edit();
        }
        self.set_search_context_for_current_space();
        if self.modal == Some(Modal::Communication) {
            self.communication.refresh = true;
        }
        if !self.launcher.searching() && !self.search_preserves_source() {
            self.local_search.saved_scroll =
                Some((self.search.context(), self.search_scroll_offset()));
            match self.search.context() {
                SearchContext::Widgets => self.widget_scroll.set_offset(0, 0),
                _ => self.app_scroll.set_offset(0, 0),
            }
        }
        self.launcher.begin_search(now, origin, self.reduced_motion);
        self.focus_search(now, None);
        self.motion_until = now;
        self.changed(now, false);
    }
    pub(super) fn close_search(&mut self, now: u64) {
        if !self.search_visible() || self.launcher.closing() {
            return;
        }
        if layout::desktop::ENABLED {
            self.dismiss_desktop_feedback();
        }
        self.search.cancel();
        self.keyboard.hide(now, self.reduced_motion);
        self.launcher.close(now, self.reduced_motion);
        if !self.launcher.searching() {
            self.keyboard.blur();
            self.finish_search_restore();
        }
        self.changed(now, false);
    }
    pub(crate) fn finish_search_restore(&mut self) {
        self.local_search.pointer = None;
        let Some((context, offset)) = self.local_search.saved_scroll.take() else {
            return;
        };
        if context != self.search.context() {
            return;
        }
        match context {
            SearchContext::Widgets => {
                let max = self.widget_scroll_max();
                self.widget_scroll.set_offset(offset, max);
            }
            _ => {
                let max = self.library_scroll_max(self.last_frame);
                self.app_scroll.set_offset(offset, max);
            }
        }
    }
    pub(crate) fn clear_local_search(&mut self) {
        self.local_search = LocalProjection::new();
    }
    pub(super) fn focus_search(&mut self, now: u64, x: Option<i32>) {
        if !self.search_active() {
            return;
        }
        // A returned search was blurred. `show` alone cannot restore ownership.
        self.keyboard.focus_context(
            crate::keyboard::Context {
                kind: crate::keyboard::InputKind::Text,
                sensitive: false,
            },
            now,
            0,
            self.reduced_motion,
        );
        if let Some(x) = x {
            let text = self.search_layout(now).text;
            let cursor = layout::text_cursor(self.search_query(), text.w, x - text.x);
            self.search.edit(|query| {
                query.set_cursor(cursor);
            });
        }
        self.keyboard.reset_caret(now);
        self.mark_dirty();
    }
    pub fn can_submit_search(&self) -> bool {
        self.search_submit_action().is_some()
    }
    pub(crate) fn search_submit_action(&self) -> Option<Action> {
        if !self.search_active()
            || self.search_query().as_str().trim().is_empty()
            || self.search_status() == Status::Pending
        {
            return None;
        }
        match self.search_mode() {
            SearchMode::Simple if self.search_context() == SearchContext::Widgets => {
                let token = gen_desktop::widgets::tags::token_at(
                    self.search_query().as_str(),
                    self.search_query().cursor(),
                );
                let pending = &self.search_query().as_str()[token.start..token.cursor];
                if !pending.is_empty()
                    && let Some((_, action)) =
                        self.widget_tag_choice(0, crate::search_layout::TagScope::Search)
                {
                    Some(action)
                } else {
                    Some(Action::HideKeyboard)
                }
            }
            SearchMode::Simple => self.local_result_action(0),
            SearchMode::Assistant => Some(Action::ExternalSearch),
        }
    }
    pub(super) fn submit_search(&mut self, now: u64) -> Option<Effect> {
        let action = self.search_submit_action()?;
        self.keyboard.cancel();
        self.activate(action, now)
    }
    pub(super) fn submit_external_search(&mut self) -> Option<Effect> {
        if !self.search_active()
            || self.search_mode() != SearchMode::Assistant
            || self.search_context() == SearchContext::Widgets
        {
            return None;
        }
        let id = self.search.begin()?;
        self.keyboard.cancel();
        self.mark_dirty();
        Some(Effect::ExternalSearch(id))
    }
    pub fn search_request(&self, id: RequestId) -> Option<Request> {
        self.search_active()
            .then(|| self.search.request(id))
            .flatten()
    }
    pub fn complete_search(
        &mut self,
        id: RequestId,
        response: Result<Response, gen_desktop::account::CloudError>,
    ) -> bool {
        let visible = self.search_active()
            || (self.modal == Some(Modal::Controls) && self.home_search_visible());
        if !visible || !self.search.complete(id, response) {
            return false;
        }
        self.system_changed();
        true
    }
    pub(crate) fn sync_search_metadata(&mut self, shell: &Shell) {
        let key = (self.desktop.revision(), shell.applications().revision());
        if self.local_search.metadata_key == Some(key) {
            return;
        }
        self.local_search.metadata.fill(None);
        for (index, widget) in self.desktop.widgets().items().iter().enumerate() {
            if let Some(widget) = widget {
                self.local_search.metadata[index] = Some(WidgetMetadata {
                    field: widget.field,
                    label: gen_app_contract::Text::new(shell.field_name(widget.field))
                        .unwrap_or(gen_app_contract::Text::EMPTY),
                    owner: gen_app_contract::Text::new(shell.field_owner_name(widget.field))
                        .unwrap_or(gen_app_contract::Text::EMPTY),
                });
            }
        }
        self.local_search.metadata_key = Some(key);
        self.local_search.key = None;
        self.refresh_local_search();
    }
    /// Invoked on mutations, not by drawing or hit testing. Stable frames only
    /// borrow the retained identities and the labels owned by their projection.
    pub(crate) fn refresh_local_search(&mut self) {
        let key = ProjectionKey {
            token: self.search.token(),
            context: self.search.context(),
            mode: self.search.mode(),
            catalog: self.catalog_revision,
            desktop: self.desktop.revision(),
            communication: self.communication.revision,
            language: self.language(),
            covered: self.session_covered(),
            cursor: if self.search_context() == SearchContext::Widgets {
                self.search_query().cursor()
            } else {
                0
            },
        };
        if self.local_search.key == Some(key) {
            return;
        }
        let query_changed = self
            .local_search
            .key
            .is_some_and(|previous| previous.token != key.token || previous.context != key.context);
        let mut items = [None; RESULT_CAPACITY];
        let mut count = 0;
        let mut push = |target| {
            if let Some(slot) = items.get_mut(count) {
                *slot = Some(target);
                count += 1;
            }
        };
        let query = self.search_query().as_str();
        let tag_choices = if !key.covered
            && key.token.is_some()
            && key.context == SearchContext::Widgets
            && key.mode == SearchMode::Simple
        {
            gen_desktop::widgets::tags::complete_at(
                self.desktop.widgets().items(),
                query,
                self.search_query().cursor(),
                None,
            )
        } else {
            [None; gen_desktop::widgets::tags::COMPLETIONS]
        };
        let matches = |text| gen_desktop::search::matches(text, query);
        if !key.covered
            && key.token.is_some()
            && !query.trim().is_empty()
            && key.mode == SearchMode::Simple
        {
            match key.context {
                SearchContext::Home | SearchContext::Applications(None) => {
                    if self.terminal_listed() && matches(self.app_label(AppId::Terminal)) {
                        push(LocalTarget::Application(AppId::Terminal));
                    }
                    for app in self.catalog.iter().flatten() {
                        if matches(self.app_label(app.id)) {
                            push(LocalTarget::Application(app.id));
                        }
                    }
                }
                SearchContext::Applications(Some(folder)) => {
                    if let Some(children) = self.desktop.orbit().children(Some(folder)) {
                        for item in children.iter().flatten() {
                            match *item {
                                gen_desktop::orbit::Item::App(id)
                                    if self.catalog_item(id).is_some()
                                        && matches(self.app_label(id)) =>
                                {
                                    push(LocalTarget::Application(id))
                                }
                                gen_desktop::orbit::Item::Folder(id)
                                    if self
                                        .desktop
                                        .orbit()
                                        .folder(id)
                                        .is_some_and(|f| matches(f.name.as_str())) =>
                                {
                                    push(LocalTarget::Folder(id))
                                }
                                _ => {}
                            }
                        }
                    }
                }
                _ => {}
            }
            if matches!(key.context, SearchContext::Home | SearchContext::Widgets) {
                for (index, widget) in self.desktop.widgets().items().iter().enumerate() {
                    let Some(widget) = widget else { continue };
                    let metadata = self.local_search.metadata[index]
                        .as_ref()
                        .filter(|m| m.field == widget.field);
                    if (key.context == SearchContext::Widgets && widget.tags.matches(query))
                        || (key.context == SearchContext::Home
                            && (matches(
                                metadata.map_or(widget.field.name(), |m| m.label.as_str()),
                            ) || metadata.is_some_and(|m| matches(m.owner.as_str()))))
                    {
                        push(LocalTarget::Widget {
                            index: index as u8,
                            field: widget.field,
                        });
                    }
                }
            }
            let projection = &self.communication.projection;
            if key.context == SearchContext::Communication(Tab::Calls)
                && projection.available
                && projection.error.is_none()
                && !projection.dial.is_empty()
                && matches(projection.dial.as_str())
            {
                push(LocalTarget::Dial);
            }
            if let SearchContext::Communication(tab @ (Tab::Contacts | Tab::Calls)) = key.context
                && projection.available
                && projection.contacts_error.is_none()
            {
                for contact in projection.contacts.iter().flatten() {
                    if (matches(contact.name.as_str()) || matches(contact.number.as_str()))
                        && let Some(id) =
                            gen_app_contract::communication::ContactId::new(contact.id)
                    {
                        push(LocalTarget::Contact { tab, id });
                    }
                }
            }
            if key.context == SearchContext::Communication(Tab::Messages)
                && projection.available
                && projection.error.is_none()
                && !projection.draft.is_empty()
                && (matches(projection.draft.as_str()) || matches(projection.recipient.as_str()))
            {
                push(LocalTarget::Draft);
            }
        }
        self.local_search.items = items;
        self.local_search.tag_choices = tag_choices;
        self.local_search.count = count;
        self.local_search.key = Some(key);
        self.local_search.revision = self.local_search.revision.saturating_add(1);
        if self.search_visible() && !key.covered {
            if self.search_preserves_source() {
                self.finish_search_restore();
                return;
            }
            // Borrow the scroll only when filtering begins, so browsing an
            // empty field cannot lose the current folder/board position.
            if self.local_search.saved_scroll.is_none() {
                self.local_search.saved_scroll =
                    Some((self.search.context(), self.search_scroll_offset()));
            }
            let max = self.search_scroll_max();
            let offset = if query_changed {
                0
            } else {
                self.search_scroll_offset()
            };
            self.search_scroll_mut().set_offset(offset, max);
        }
    }
    pub fn local_search_count(&self) -> usize {
        self.local_search.count
    }
    pub(crate) fn local_result_action(&self, index: usize) -> Option<Action> {
        if self.local_search.revision == u64::MAX {
            return None;
        }
        Some(Action::SearchSelection(Selection {
            target: self.local_search.items.get(index).copied().flatten()?,
            revision: self.local_search.revision,
        }))
    }
    fn valid_selection(&self, selection: Selection) -> bool {
        self.search_active()
            && selection.revision != u64::MAX
            && selection.revision == self.local_search.revision
            && self.local_search.items.contains(&Some(selection.target))
    }
    pub(crate) fn search_selection_application(&self, selection: Selection) -> Option<AppId> {
        match selection.target {
            LocalTarget::Application(id) if self.valid_selection(selection) => Some(id),
            _ => None,
        }
    }
    pub(super) fn select_local_search(&mut self, selection: Selection, now: u64) -> Option<Effect> {
        self.refresh_local_search();
        if !self.valid_selection(selection) {
            return None;
        }
        let action = match selection.target {
            LocalTarget::Application(id) => Action::Launch(id),
            LocalTarget::Folder(id) => Action::Folder(id),
            LocalTarget::Widget { index, .. } => Action::EditWidget(usize::from(index)),
            LocalTarget::Contact {
                tab: Tab::Contacts,
                id,
            } => Action::CommunicationContact(id.get()),
            LocalTarget::Contact {
                tab: Tab::Calls,
                id,
            } => Action::CommunicationPrepare(
                id,
                gen_app_contract::communication::ComposeTarget::Phone,
            ),
            LocalTarget::Contact { .. } => return None,
            LocalTarget::Draft | LocalTarget::Dial => {
                self.close_search(now);
                return None;
            }
        };
        if matches!(
            selection.target,
            LocalTarget::Contact { .. } | LocalTarget::Folder(_)
        ) {
            self.search.cancel();
            self.keyboard.blur();
            self.launcher.close(now, true);
        }
        self.activate(action, now)
    }
    pub(super) fn select_search_suggestion(&mut self, index: usize, now: u64) -> Option<Effect> {
        if !self.search_active() {
            return None;
        }
        if let Some(Response::Suggestions(items)) = self.search.response() {
            match items.get(index).copied().flatten()?.target {
                Target::Application(id) if self.catalog_item(id).is_some() => {
                    self.activate(Action::Launch(id), now)
                }
                Target::Service(_) => {
                    self.notify("Service indisponible.", now);
                    None
                }
                _ => None,
            }
        } else {
            None
        }
    }
}
pub(crate) struct LocalResult<'a> {
    pub action: Action,
    pub label: &'a str,
    pub detail: &'a str,
    pub application: Option<AppId>,
}
impl UiState {
    pub(crate) fn local_result(&self, index: usize) -> Option<LocalResult<'_>> {
        let action = self.local_result_action(index)?;
        let target = self.local_search.items.get(index).copied().flatten()?;
        let (label, detail, application) = match target {
            LocalTarget::Application(id) => (self.app_label(id), "", Some(id)),
            LocalTarget::Folder(id) => (
                self.desktop.orbit().folder(id)?.name.as_str(),
                self.tr("Dossier"),
                None,
            ),
            LocalTarget::Widget { index, field } => {
                let metadata = self.local_search.metadata[usize::from(index)]
                    .as_ref()
                    .filter(|m| m.field == field);
                (
                    metadata.map_or(field.name(), |m| m.label.as_str()),
                    metadata.map_or("", |m| m.owner.as_str()),
                    None,
                )
            }
            LocalTarget::Contact { id, .. } => {
                let contact = self
                    .communication
                    .projection
                    .contacts
                    .iter()
                    .flatten()
                    .find(|c| c.id == id.get())?;
                (contact.name.as_str(), contact.number.as_str(), None)
            }
            LocalTarget::Draft => (
                self.tr("Brouillon local"),
                self.communication.projection.recipient.as_str(),
                None,
            ),
            LocalTarget::Dial => (self.communication.projection.dial.as_str(), "", None),
        };
        Some(LocalResult {
            action,
            label,
            detail,
            application,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;

    fn full_catalogue(ui: &mut UiState) {
        let template = ui.catalog[0].unwrap();
        for (index, item) in ui.catalog.iter_mut().enumerate() {
            *item = Some(CatalogItem {
                id: AppId([index as u8 + 20; 32]),
                name: gen_app_contract::Text::literal("Application"),
                ..template
            });
        }
        ui.catalog_revision = 1;
        ui.reconcile_library();
    }

    #[test]
    fn tag_drafts_and_caret_moves_do_not_rebuild_the_retained_search_projection() {
        let mut ui = UiState::new();
        ui.activate(Action::ReducedMotion, 0);
        let mut plan = ui.desktop().widgets().plan();
        plan.items[0].as_mut().unwrap().tags.add("temps").unwrap();
        ui.apply_widget_plan(plan).unwrap();
        ui.navigate(Screen::Widgets, 10);
        ui.open_search(20);
        ui.activate(Action::Character('t'), 30);
        ui.activate(Action::EditWidget(0), 40);
        ui.activate(Action::EditWidgetTags, 50);
        let revision = ui.local_search.revision;
        for (i, key) in [
            gen_hal::KeyCode::Character('p'),
            gen_hal::KeyCode::Character('r'),
            gen_hal::KeyCode::Character('o'),
            gen_hal::KeyCode::Left,
            gen_hal::KeyCode::Right,
        ]
        .into_iter()
        .enumerate()
        {
            ui.key(key, 60 + i as u64);
            assert_eq!(ui.local_search.revision, revision);
        }
        assert_eq!(ui.search_query().as_str(), "t");
        ui.activate(Action::AddWidgetTag, 100);
        assert_eq!(
            ui.local_search.revision,
            revision + 1,
            "a real tag mutation invalidates the results"
        );
        std::println!("SEARCH_OWNER_REBUILDS draft=0 committed_tag=1");
    }

    #[test]
    fn projection_is_bounded_and_stable_redraws_do_not_rebuild_selection() {
        let mut ui = UiState::new();
        ui.open_search(0);
        ui.activate(Action::Character('n'), 250);
        let revision = ui.local_search.revision;
        for _ in 0..240 {
            ui.system_changed();
        }
        assert_eq!(ui.local_search.revision, revision);
        ui.search.edit(|query| query.move_cursor(-1));
        ui.mark_dirty();
        assert_eq!(
            ui.local_search.revision, revision,
            "caret changes do not repeat filtering"
        );
        ui.activate(Action::Character('é'), 300);
        assert!(ui.local_search.revision > revision);
        let bytes = core::mem::size_of::<LocalProjection>();
        assert!(
            bytes <= 6 * 1024,
            "projection exceeds its fixed 6 KiB budget: {bytes}"
        );
        std::println!(
            "LocalProjection: {bytes} bytes; capacity {RESULT_CAPACITY}; 12 public widget declarations"
        );
    }

    #[test]
    fn closing_and_reversing_search_restore_the_original_deep_catalogue_scroll() {
        let mut ui = UiState::new();
        full_catalogue(&mut ui);
        ui.navigate(Screen::Applications, 0);
        ui.toggle_library_expanded(1);
        assert_eq!(ui.library_item_count(), gen_app_contract::APP_CAPACITY);
        ui.app_scroll.set_offset(600, ui.library_scroll_max(1000));
        assert_eq!(ui.app_scroll_offset(), 600);
        ui.open_search(1000);
        ui.activate(Action::Character('a'), 1250);
        assert_eq!(ui.local_search_count(), gen_app_contract::APP_CAPACITY);
        ui.app_scroll.set_offset(100, ui.search_scroll_max());
        ui.close_search(1300);
        ui.open_search(1400);
        assert_eq!(
            ui.app_scroll_offset(),
            100,
            "reversal keeps the result scroll"
        );
        ui.close_search(1700);
        ui.advance_launcher(1940);
        assert!(!ui.search_visible());
        assert_eq!(
            ui.app_scroll_offset(),
            600,
            "close restores the pre-search catalogue scroll"
        );
    }

    #[test]
    fn empty_search_borrows_no_scroll_and_clearing_restores_the_last_browsed_position() {
        for screen in [Screen::Applications, Screen::Widgets] {
            let mut ui = UiState::new();
            ui.activate(Action::ReducedMotion, 0);
            full_catalogue(&mut ui);
            let mut plan = gen_desktop::widgets::Plan {
                version: 1,
                items: [None; gen_desktop::widgets::CAPACITY],
            };
            for (index, slot) in plan.items.iter_mut().enumerate() {
                *slot = Some(gen_desktop::widgets::Widget::new(
                    Field::Uptime,
                    index as u8,
                ));
            }
            ui.apply_widget_plan(plan).unwrap();
            ui.navigate(screen, 10);
            ui.toggle_library_expanded(11);
            let set_scroll = |ui: &mut UiState, offset| match screen {
                Screen::Applications => ui.app_scroll.set_offset(offset, ui.library_scroll_max(20)),
                _ => ui.widget_scroll.set_offset(offset, ui.widget_scroll_max()),
            };
            set_scroll(&mut ui, 200);
            ui.open_search(20);
            ui.advance(30);
            assert_eq!(
                ui.search_scroll_offset(),
                200,
                "opening must keep source scroll"
            );
            assert_eq!(ui.search_source_scroll(), None);
            set_scroll(&mut ui, 250);
            ui.activate(Action::Character(' '), 40);
            ui.advance(40);
            assert_eq!(ui.search_scroll_offset(), 250);
            ui.activate(Action::Character('a'), 50);
            assert_eq!(ui.search_source_scroll(), Some(250));
            assert_eq!(ui.search_scroll_offset(), 0);
            ui.activate(Action::Erase, 60);
            ui.advance(60);
            assert_eq!(ui.search_scroll_offset(), 250);
            assert_eq!(ui.search_source_scroll(), None);
            ui.close_search(70);
            assert_eq!(ui.search_scroll_offset(), 250);
        }
    }

    #[test]
    fn controls_keep_the_retained_result_scroll_separate_from_the_catalogue_extent() {
        let mut ui = UiState::new();
        ui.activate(Action::ReducedMotion, 0);
        full_catalogue(&mut ui);
        ui.navigate(Screen::Applications, 10);
        ui.open_search(20);
        ui.activate(Action::Character('a'), 30);
        let max = ui.search_scroll_max();
        assert!(max > ui.library_scroll_max(30));
        ui.app_scroll.set_offset(max, max);
        ui.open(Modal::Controls, 40);
        ui.advance(50);
        assert_eq!(ui.app_scroll_offset(), max);
        ui.close(60);
        assert!(ui.search_visible());
        assert_eq!(ui.app_scroll_offset(), max);
        assert!(!ui.keyboard.focused());
    }

    #[test]
    fn search_ends_editing_and_restores_scroll_beyond_the_old_grid_extent() {
        use gen_desktop::{Handedness, orbit::Item};
        for hand in Handedness::ALL {
            let mut ui = UiState::new();
            ui.activate(Action::ReducedMotion, 0);
            ui.set_handedness(hand, 0);
            full_catalogue(&mut ui);
            for i in 0..gen_desktop::orbit::CATEGORIES {
                let id = ui.desktop.create_category(None, "Section").unwrap();
                ui.desktop
                    .reorder_library(Item::Category(id), None, i * 2)
                    .unwrap();
            }
            ui.navigate(Screen::Applications, 10);
            let max = ui.library_scroll_max(20);
            assert!(max > layout::apps_scroll_max(ui.library_item_count()));
            ui.app_scroll.set_offset(max, max);
            ui.begin_edit(20);
            ui.open_search(30);
            assert!(!ui.editing());
            ui.activate(Action::Character('a'), 40);
            assert_eq!(ui.local_search_count(), gen_app_contract::APP_CAPACITY);
            ui.close_search(50);
            assert_eq!(ui.app_scroll_offset(), max);
            assert_eq!(ui.radial_level(), None);
        }
    }

    #[test]
    fn reduced_motion_close_restores_the_original_widget_board_scroll() {
        let mut ui = UiState::new();
        ui.activate(Action::ReducedMotion, 0);
        let mut plan = gen_desktop::widgets::Plan {
            version: 1,
            items: [None; gen_desktop::widgets::CAPACITY],
        };
        for (index, item) in plan.items.iter_mut().enumerate() {
            *item = Some(gen_desktop::widgets::Widget::new(
                Field::Uptime,
                index as u8,
            ));
        }
        ui.apply_widget_plan(plan).unwrap();
        ui.navigate(Screen::Widgets, 10);
        ui.widget_scroll.set_offset(300, ui.widget_scroll_max());
        let original = ui.widget_scroll_offset();
        assert!(original > 0);
        ui.open_search(20);
        ui.activate(Action::Character('s'), 30);
        ui.widget_scroll.set_offset(50, ui.search_scroll_max());
        ui.close_search(40);
        assert!(!ui.search_visible());
        assert_eq!(ui.widget_scroll_offset(), original);
    }

    #[test]
    fn calls_search_matches_prepared_number_and_authorized_contact_without_calling() {
        use gen_app_contract::communication::{
            Command, ComposeTarget, Contact, ContactId, Projection,
        };
        let mut ui = UiState::new();
        ui.activate(Action::ReducedMotion, 0);
        ui.modal = Some(Modal::Communication);
        ui.communication.tab = Tab::Calls;
        let mut projection = Projection::EMPTY;
        projection.available = true;
        projection.dial = gen_app_contract::Text::literal("0612345678");
        projection.contacts[0] = Some(Contact {
            id: 7,
            name: gen_app_contract::Text::literal("Élodie"),
            number: gen_app_contract::Text::literal("0612345678"),
            favorite: false,
        });
        ui.communication.projection = projection;
        ui.communication.revision += 1;
        ui.open_search(10);
        ui.activate(Action::Character('6'), 20);
        assert_eq!(ui.local_search_count(), 2);
        assert!(matches!(
            ui.local_result_action(0),
            Some(Action::SearchSelection(Selection {
                target: LocalTarget::Dial,
                ..
            }))
        ));
        ui.activate(Action::Erase, 30);
        for ch in "elodie".chars() {
            ui.activate(Action::Character(ch), 40);
        }
        assert_eq!(ui.local_search_count(), 1);
        assert_eq!(ui.keyboard.context().kind, crate::keyboard::InputKind::Text);
        assert!(ui.can_submit_search());
        let Some(Effect::Communication(request)) = ui.submit_search(50) else {
            panic!("prepare only through the communication owner");
        };
        assert_eq!(
            request.command,
            Command::PrepareContact {
                id: ContactId::new(7).unwrap(),
                target: ComposeTarget::Phone
            }
        );
    }
}
