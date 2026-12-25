//! Retained declarative parents, not bitmap copies. Allocation is confined to
//! validated scene changes; tracking and rendering only borrow retained scenes.
use super::*;
use crate::navigation::{Direction, Motion, Spec};
use alloc::sync::Arc;
use gen_app_contract::scene::{AppScene, NavigationChange as Change};
const DEPTH: usize = 12;
struct PrivateScene(
    AppScene,
    Option<Arc<gen_app_contract::scene::segmented::SceneSet>>,
);
impl Drop for PrivateScene {
    fn drop(&mut self) {
        self.0.clear();
    }
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct Owner {
    pub app: AppId,
    pub artifact: [u8; 32],
    pub generation: u64,
}
struct History {
    owner: Owner,
    parents: [Option<Arc<PrivateScene>>; DEPTH],
    len: usize,
    used: u64,
    scrolls: [(u16, i32); DEPTH],
}
struct Transition {
    app: AppId,
    old: Option<Arc<PrivateScene>>,
    motion: Motion<u16>,
    arrived: bool,
}
pub(crate) struct Routes {
    histories: [Option<History>; gen_app_contract::PRESENTATION_CAPACITY],
    clock: u64,
    motion: Option<Transition>,
    limit: usize,
}
impl Routes {
    pub fn retained_bytes(&self) -> usize {
        let parents = self
            .histories
            .iter()
            .flatten()
            .map(|h| h.parents.iter().flatten().count())
            .sum::<usize>();
        (parents + usize::from(self.motion.as_ref().is_some_and(|m| m.old.is_some())))
            * (core::mem::size_of::<PrivateScene>() + 2 * core::mem::size_of::<usize>())
    }
    pub const fn new() -> Self {
        Self {
            histories: [const { None }; gen_app_contract::PRESENTATION_CAPACITY],
            clock: 0,
            motion: None,
            limit: gen_app_contract::RESIDENT_CAPACITY,
        }
    }
    pub fn cancel_motion(&mut self) {
        self.motion = None;
    }
    pub fn set_windowed(&mut self, windowed: bool) {
        self.limit = if windowed {
            gen_app_contract::PRESENTATION_CAPACITY
        } else {
            gen_app_contract::RESIDENT_CAPACITY
        };
        for history in &mut self.histories[self.limit..] {
            *history = None;
        }
        self.motion = None;
    }
    pub fn clear(&mut self) {
        let limit = self.limit;
        *self = Self::new();
        self.limit = limit;
    }
    pub fn prune(&mut self, shell: &Shell) {
        for h in &mut self.histories {
            if h.as_ref().is_some_and(|h| {
                shell.applications().get(h.owner.app).is_none_or(|a| {
                    !a.running()
                        || h.owner
                            != Owner {
                                app: a.id,
                                artifact: a.artifact,
                                generation: a.instance_generation,
                            }
                })
            }) {
                if self
                    .motion
                    .as_ref()
                    .is_some_and(|t| h.as_ref().is_some_and(|h| t.app == h.owner.app))
                {
                    self.motion = None;
                }
                *h = None;
            }
        }
    }
    fn history(&self, id: AppId) -> Option<&History> {
        self.histories.iter().flatten().find(|h| h.owner.app == id)
    }
    pub fn remember_scroll(&mut self, id: AppId, route: u16, offset: i32) {
        if route == 0 {
            return;
        }
        if let Some(h) = self
            .histories
            .iter_mut()
            .flatten()
            .find(|h| h.owner.app == id)
        {
            let index = h
                .scrolls
                .iter()
                .position(|(r, _)| *r == route)
                .or_else(|| h.scrolls.iter().position(|(r, _)| *r == 0));
            if let Some(i) = index {
                h.scrolls[i] = (route, offset);
            }
        }
    }
    pub fn scroll(&self, id: AppId, route: u16) -> i32 {
        self.history(id)
            .and_then(|h| h.scrolls.iter().find(|(r, _)| *r == route))
            .map_or(0, |(_, offset)| *offset)
    }
    pub fn parent(&self, id: AppId, parent: u16) -> Option<&AppScene> {
        let h = self.history(id)?;
        h.parents
            .get(h.len.checked_sub(1)?)?
            .as_ref()
            .map(|s| &s.0)
            .filter(|s| s.navigation.route == parent)
    }
    #[cfg(test)]
    pub fn accept(
        &mut self,
        owner: Owner,
        old: Option<&AppScene>,
        next: &AppScene,
        spec: Spec,
        now: u64,
        reduced: bool,
    ) {
        self.accept_segments(owner, old, next, None, spec, now, reduced);
    }
    #[allow(clippy::too_many_arguments)]
    pub fn accept_segments(
        &mut self,
        owner: Owner,
        old: Option<&AppScene>,
        next: &AppScene,
        old_segments: Option<Arc<gen_app_contract::scene::segmented::SceneSet>>,
        spec: Spec,
        now: u64,
        reduced: bool,
    ) {
        let id = owner.app;
        self.clock = self.clock.saturating_add(1);
        let index = self
            .histories
            .iter()
            .take(self.limit)
            .position(|h| h.as_ref().is_some_and(|h| h.owner.app == id))
            .or_else(|| {
                self.histories
                    .iter()
                    .take(self.limit)
                    .position(Option::is_none)
            })
            .unwrap_or_else(|| {
                self.histories
                    .iter()
                    .take(self.limit)
                    .enumerate()
                    .min_by_key(|(_, h)| h.as_ref().map_or(0, |h| h.used))
                    .map_or(0, |(i, _)| i)
            });
        if self.histories[index]
            .as_ref()
            .is_none_or(|h| h.owner != owner)
        {
            self.histories[index] = Some(History {
                owner,
                parents: core::array::from_fn(|_| None),
                len: 0,
                used: self.clock,
                scrolls: [(0, 0); DEPTH],
            });
        }
        let h = self.histories[index].as_mut().expect("history slot");
        h.used = self.clock;
        if next.navigation.route == 0 || next.navigation.change == Change::Reset {
            h.parents.fill_with(|| None);
            h.len = 0;
            self.motion = None;
            return;
        }
        let Some(old) = old else {
            return;
        };
        if old.navigation.route == next.navigation.route {
            return;
        }
        let old = Arc::new(PrivateScene(*old, old_segments));
        let direction = match next.navigation.change {
            Change::Push if next.navigation.parent == old.0.navigation.route && h.len < DEPTH => {
                h.parents[h.len] = Some(old.clone());
                h.len += 1;
                Direction::Forward
            }
            Change::Pop
                if h.len > 0
                    && h.parents[h.len - 1]
                        .as_ref()
                        .is_some_and(|s| s.0.navigation.route == next.navigation.route) =>
            {
                h.len -= 1;
                h.parents[h.len] = None;
                Direction::Back
            }
            Change::Replace => {
                self.motion = None;
                return;
            }
            _ => {
                h.parents.fill_with(|| None);
                h.len = 0;
                self.motion = None;
                return;
            }
        };
        if reduced || spec.animation == crate::navigation::Animation::None {
            self.motion = None;
            return;
        }
        if let Some(t) = &mut self.motion
            && t.app == id
            && t.motion.to == next.navigation.route
            && direction == Direction::Back
        {
            t.old = Some(old);
            t.arrived = true;
            return;
        }
        self.motion = Some(Transition {
            app: id,
            motion: Motion::new(
                old.0.navigation.route,
                next.navigation.route,
                direction,
                spec,
                now,
            ),
            old: Some(old),
            arrived: true,
        });
    }
    pub fn begin(&mut self, id: AppId, current: &AppScene, spec: Spec, now: u64) -> bool {
        if self.parent(id, current.navigation.parent).is_none() {
            return false;
        }
        let mut motion = Motion::new(
            current.navigation.route,
            current.navigation.parent,
            Direction::Back,
            spec,
            now,
        );
        motion.track(0);
        self.motion = Some(Transition {
            app: id,
            old: None,
            motion,
            arrived: false,
        });
        true
    }
    pub fn scene_set<'a>(
        &'a self,
        id: AppId,
        scene: &AppScene,
    ) -> Option<&'a gen_app_contract::scene::segmented::SceneSet> {
        self.history(id)
            .into_iter()
            .flat_map(|h| h.parents.iter().flatten())
            .chain(
                self.motion
                    .as_ref()
                    .filter(|m| m.app == id)
                    .and_then(|m| m.old.as_ref()),
            )
            .find(|p| core::ptr::eq(&p.0, scene))
            .and_then(|p| p.1.as_deref())
    }
    pub fn scene_sets(
        &self,
    ) -> impl Iterator<Item = &Arc<gen_app_contract::scene::segmented::SceneSet>> {
        self.histories
            .iter()
            .flatten()
            .flat_map(|h| h.parents.iter().flatten())
            .chain(self.motion.as_ref().and_then(|m| m.old.as_ref()))
            .filter_map(|p| p.1.as_ref())
    }
    pub fn track(&mut self, p: i32) {
        if let Some(t) = &mut self.motion {
            t.motion.track(p);
        }
    }
    pub fn release(&mut self, p: i32, commit: bool, now: u64) {
        if let Some(t) = &mut self.motion {
            t.motion.settle(p, commit, now);
            if !commit {
                t.arrived = true;
            }
        }
    }
    pub fn animating(&self, now: u64) -> bool {
        self.motion
            .as_ref()
            .is_some_and(|t| t.motion.active(now) && !t.motion.tracking())
    }
    pub fn presented(&self) -> bool {
        self.motion.is_some()
    }
    pub fn advance(&mut self, now: u64) {
        if self
            .motion
            .as_ref()
            .is_some_and(|t| t.arrived && !t.motion.active(now))
        {
            self.motion = None;
        }
    }
    pub fn layers<'a>(
        &'a self,
        id: AppId,
        current: &'a AppScene,
        now: u64,
        handedness: gen_desktop::Handedness,
    ) -> Option<(&'a AppScene, &'a AppScene, crate::navigation::Style)> {
        let t = self.motion.as_ref().filter(|t| t.app == id)?;
        let from = t.old.as_ref().map_or(current, |s| &s.0);
        let to = if t.old.is_some() {
            current
        } else {
            self.parent(id, t.motion.to)?
        };
        let mut style = t.motion.style(now).with_handedness(handedness);
        // The shell header is composed once, with native view-owned insets.
        let top = if from.chrome.system_header == gen_app_contract::scene::Visibility::Hidden {
            0
        } else {
            layout::HEADER_HEIGHT
        };
        for layer in [&mut style.from, &mut style.to] {
            layer.clip.y = top;
            layer.clip.h = crate::HEIGHT as i32 - top;
        }
        Some((from, to, style))
    }
}
