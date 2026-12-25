//! Text focus belongs to one native scene and is cleared at navigation/lock.
use super::*;
use gen_app_contract::{
    Text,
    scene::{AppEvent, NodeKind},
};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PresentedApp {
    pub id: AppId,
    pub mount: workspace::AppMount,
}
impl UiState {
    /// A visible task can be mounted by the launcher without owning a window.
    pub fn presented_app(&self) -> Option<PresentedApp> {
        if self.session_covered() || self.closing {
            return None;
        }
        match self.modal {
            Some(Modal::Application(id)) => Some(PresentedApp {
                id,
                mount: workspace::AppMount::Window,
            }),
            Some(Modal::Communication) => {
                let tab = self.communication.route.owner()?;
                let id = tab.application();
                self.workspace
                    .task(id)
                    .filter(|task| task.mount == workspace::AppMount::Communication(tab))
                    .map(|_| PresentedApp {
                        id,
                        mount: workspace::AppMount::Communication(tab),
                    })
            }
            _ => None,
        }
    }
    /// Visible public geometry only. Passive text/surface nodes are included,
    /// but private text/value/asset bytes are never part of this projection.
    pub fn application_node_rect(&self, node_id: u16, now: u64) -> Option<crate::Rect> {
        self.presented_app()?;
        if self.lock_handoff_active(now)
            || self.window_compositing()
            || self.search_visible()
            || self.native_routes.presented()
            || self
                .communication
                .motion
                .is_some_and(|motion| motion.active(now))
        {
            return None;
        }
        let node = self.active_nodes().find(|node| node.id == node_id)?;
        let layout = self.application_layout();
        let mut rect = layout.rect(node, self.application_offset(now));
        let mut visible = crate::Rect::new(
            layout.content.x,
            layout.content.y,
            layout.content.w,
            (self.application_bottom(now) - layout.content.y).max(0),
        );
        if self.modal == Some(Modal::Communication) {
            let offset = self.launcher_layout(now).communication_content_offset();
            rect.y += offset;
            visible.y += offset;
        }
        let clipped = rect.intersection(visible).intersection(layout::CANVAS);
        (clipped.w > 0 && clipped.h > 0).then_some(clipped)
    }
    /// Interaction geometry uses the same visibility, transform and clipping as
    /// passive diagnostics; including a passive node never makes it clickable.
    pub fn application_target(&self, node_id: u16, now: u64) -> Option<crate::Rect> {
        self.active_nodes().find(|node| {
            node.id == node_id
                && (node.kind.input()
                    || node.kind.circular()
                    || node.kind == NodeKind::Row
                    || node.kind == NodeKind::Canvas
                    || node.kind == NodeKind::Command)
        })?;
        self.application_node_rect(node_id, now)
    }
    pub fn application_geometry(
        &self,
        now: u64,
    ) -> impl Iterator<Item = (u16, NodeKind, crate::Rect)> + '_ {
        self.active_nodes().filter_map(move |node| {
            self.application_node_rect(node.id, now)
                .map(|rect| (node.id, node.kind, rect))
        })
    }
    /// Enumerate at most the admitted scene's 128 nodes; identifiers are sparse.
    pub fn application_targets(&self, now: u64) -> impl Iterator<Item = (u16, crate::Rect)> + '_ {
        self.active_nodes().filter_map(move |node| {
            self.application_target(node.id, now)
                .map(|rect| (node.id, rect))
        })
    }
    pub fn application_stats(&self) -> crate::ApplicationStats {
        self.app_stats
    }
    pub fn reset_application_stats(&mut self) {
        self.app_stats = crate::ApplicationStats::EMPTY;
    }
    pub(super) fn mark_application_region(&mut self, rect: crate::Rect) {
        let previous = self.app_damage;
        let regional = !self.dirty || previous.is_some();
        self.mark_dirty();
        if regional {
            self.app_damage = Some(if let Some(a) = previous {
                let x = a.x.min(rect.x);
                let y = a.y.min(rect.y);
                crate::Rect::new(
                    x,
                    y,
                    (a.x + a.w).max(rect.x + rect.w) - x,
                    (a.y + a.h).max(rect.y + rect.h) - y,
                )
            } else {
                rect
            });
        }
    }
    pub(crate) fn application_damage(&self, now: u64) -> Option<crate::Rect> {
        if self.session_covered()
            || self.presented_app().is_none()
            || self.animating(now)
            || self.interacting()
            || self.window_compositing()
            || self.native_routes.presented()
            || self.closing
            || self.vectors.changed
            || self.toast_until > now
            || self.notice_expired(now)
            || self.navigation_hint_changed(now)
            || now / 1000 != self.last_second
        {
            return None;
        }
        self.app_scene.as_ref()?;
        let layout = self.application_layout();
        let area = if self.dirty {
            self.app_damage?
        } else {
            if self.keyboard.caret_visible(now) == self.keyboard.caret_visible(self.last_frame) {
                return None;
            }
            let node = self
                .active_nodes()
                .find(|n| Some(n.id) == self.app_input_focus)?;
            layout.rect(node, self.application_offset(now))
        };
        // All nodes are clipped to their rectangles. Recompose the whole painter
        // sequence in this region, including overlapping neighbours.
        let visible = crate::Rect::new(
            layout.content.x,
            layout.content.y,
            layout.content.w,
            self.application_bottom(now) - layout.content.y,
        );
        let area = area
            .intersection(visible)
            .intersection(crate::layout::CANVAS);
        (area.w > 0 && area.h > 0).then_some(area)
    }
    pub fn application_layout(&self) -> layout::application::AppLayout {
        if (self.modal == Some(Modal::Communication)
            || self.covered_modal() == Some(Modal::Communication))
            && self.communication.route.owner().is_some()
        {
            return self.communication_layout_for(self.communication.route, self.last_frame);
        }
        if self.window_mode() == gen_desktop::windows::Mode::Windowed
            && let Some(app) = self.foreground_window()
            && let Some(area) = self.desktop_layout(app)
        {
            return area;
        }
        layout::application::AppLayout::immersive(self.app_scene.as_ref())
    }
    pub(super) fn clear_application_input(&mut self) {
        self.app_input.clear();
        self.app_input_focus = None;
        if let Some(event) = self.pending_app_event.as_mut() {
            event.clear();
        }
        self.pending_app_event = None;
    }
    pub(super) fn focus_application_input(&mut self, node: u16, now: u64) {
        if self.presented_app().is_none() {
            return;
        }
        let Some(field) = self
            .active_nodes()
            .find(|n| n.id == node && n.kind.input())
            .copied()
        else {
            return;
        };
        let mut value = gen_app_contract::Text::<96>::new(
            self.application_input_value(node)
                .unwrap_or(field.text.as_str()),
        )
        .unwrap_or(field.text);
        self.app_input.clear();
        for c in value.as_str().chars() {
            self.app_input.insert(c);
        }
        value.clear();
        self.app_input_focus = Some(node);
        self.keyboard
            .set_layer(if field.kind == NodeKind::PhoneInput {
                crate::keyboard::Layer::Numbers
            } else {
                crate::keyboard::Layer::Letters
            });
        self.keyboard.focus(now, 0, self.reduced_motion);
        self.redraw_overlay();
    }
    pub(super) fn edit_application_input(
        &mut self,
        id: AppId,
        edit: Edit,
        now: u64,
    ) -> Option<Effect> {
        let node = self.app_input_focus?;
        let old_offset = self.application_offset(now);
        match edit {
            Edit::Insert(c) => {
                if self
                    .active_nodes()
                    .any(|n| n.id == node && n.kind == NodeKind::PhoneInput)
                    && (!c.is_ascii()
                        || !(c.is_ascii_digit() || "+*# ()-".contains(c))
                        || self.app_input.as_str().len() >= 32)
                {
                    return None;
                }
                self.app_input.insert(c);
            }
            Edit::Backspace => self.app_input.delete_backward(),
            Edit::Clear => self.app_input.clear(),
            Edit::Move(n) => {
                self.app_input.move_cursor(n);
                self.keyboard.reset_caret(now);
                self.application_input_changed(node, old_offset, now);
                return None;
            }
            Edit::Submit => {
                // A FIFO source echo may precede the last keys while the
                // focused buffer already contains them. Commit that buffer
                // to its ordinary optimistic projection before blurring.
                // The TextChanged events were emitted by each key already.
                self.retain_application_input(node)?;
                self.app_input_focus = None;
                self.app_input.clear();
                self.keyboard.hide(now, self.reduced_motion);
                self.mark_dirty();
                return None;
            }
        }
        let text = self.retain_application_input(node)?;
        self.keyboard.reset_caret(now);
        self.application_input_changed(node, old_offset, now);
        Some(Effect::AppEvent(id, AppEvent::TextChanged(node, text)))
    }
    fn retain_application_input(&mut self, node: u16) -> Option<Text<96>> {
        let text = Text::new(self.app_input.as_str()).ok()?;
        if let Some(field) = self
            .app_scene
            .as_mut()
            .and_then(|s| s.nodes.iter_mut().flatten().find(|n| n.id == node))
        {
            field.text.clear();
            field.text = text;
            self.app_text.refresh(field, &mut self.app_stats);
        } else {
            self.app_segments.edit_input(node, text);
        }
        Some(text)
    }
    fn application_input_changed(&mut self, id: u16, old_offset: i32, now: u64) {
        let offset = self.application_offset(now);
        let node = self.active_nodes().find(|n| n.id == id).copied();
        if old_offset == offset
            && let Some(node) = node
        {
            self.mark_application_region(self.application_layout().rect(&node, offset));
        } else {
            self.mark_dirty();
        }
        self.revision = self.revision.wrapping_add(1);
    }
    pub fn take_application_event(&mut self) -> Option<(AppId, AppEvent)> {
        if let Some((id, sample)) = self.app_segments.take() {
            return self
                .presented_app()
                .filter(|a| a.id == id)
                .map(|_| (id, AppEvent::Pointer(sample)));
        }
        if let Some(event) = self.take_communication_prefill() {
            return Some(event);
        }
        let mut event = self.pending_app_event.take()?;
        let Some(app) = self.presented_app() else {
            event.clear();
            return None;
        };
        Some((app.id, event))
    }
    pub(crate) fn application_offset(&self, now: u64) -> i32 {
        let scroll = if self.modal == Some(Modal::Communication) {
            -self.communication_scroll_offset()
        } else if self.window_mode() == gen_desktop::windows::Mode::Windowed {
            self.presented_app().map_or(0, |app| {
                self.desktop_content_offset(app.id, self.app_scene.as_ref())
            })
        } else {
            0
        };
        let bottom = self
            .app_input_focus
            .and_then(|id| self.active_nodes().find(|n| n.id == id))
            .map_or(0, |n| {
                let r = self.application_layout().rect(n, scroll);
                if n.kind == NodeKind::TextArea {
                    let (_, y) = self
                        .app_text
                        .get(n.id)
                        .filter(|_| n.text.as_str() == self.app_input.as_str())
                        .map_or_else(
                            || {
                                layout::application::caret(
                                    self.app_input.as_str(),
                                    self.app_input.cursor(),
                                    r.w - 36,
                                )
                            },
                            |m| m.caret(self.app_input.cursor()),
                        );
                    r.y + 18 + y + crate::Font::Body.height() + 12
                } else {
                    r.y + r.h
                }
            });
        scroll
            - (bottom - (crate::keyboard::layout::PANEL.y - 16)).max(0)
                * self.keyboard.progress(now)
                / 1024
    }
    pub(crate) fn application_bottom(&self, now: u64) -> i32 {
        if self.keyboard.progress(now) > 0 {
            crate::keyboard::layout::PANEL.y + self.keyboard.offset(now)
        } else {
            let area = if self.modal == Some(Modal::Communication) {
                self.communication_app_area(now)
            } else {
                self.application_layout().content
            };
            area.y + area.h
        }
    }
}
