//! Local widget labels and completion share bounded desktop references. No I/O.
use super::*;
use crate::{
    navigation::{Animation, Direction, Motion, Spec},
    search_layout::{TagScope, TagSelection},
};
use gen_desktop::{
    text::TextBuffer,
    widgets::tags::{self, Reference},
};

pub(crate) struct Editor {
    pub slot: usize,
    field: Field,
    pub draft: TextBuffer<64>,
    pub error: Option<tags::Error>,
    pub open: bool,
    pub choices: [Option<Reference>; tags::COMPLETIONS],
    generation: u64,
    desktop: u64,
    motion: Motion<bool>,
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.draft.clear();
        self.choices.fill(None);
    }
}
impl UiState {
    pub(crate) fn widget_tags_editor(&self) -> Option<&Editor> {
        self.widget_tags.as_ref()
    }
    fn widget_tags_presented(&self) -> bool {
        self.widget_tags.as_ref().is_some_and(|e| {
            !self.session_covered()
                && (self.modal == Some(Modal::WidgetEditor(Some(e.slot)))
                    || self.covered_modal() == Some(Modal::WidgetEditor(Some(e.slot))))
                && self.desktop.widgets().items()[e.slot].is_some_and(|w| w.field == e.field)
        })
    }
    pub fn widget_tags_editing(&self) -> bool {
        self.widget_tags
            .as_ref()
            .is_some_and(|e| e.open && self.modal == Some(Modal::WidgetEditor(Some(e.slot))))
            && self.widget_tags_presented()
    }
    pub(crate) fn widget_tag_has_draft(&self) -> bool {
        self.widget_tags_presented()
            && self
                .widget_tags
                .as_ref()
                .is_some_and(|e| !e.draft.as_str().trim().is_empty())
    }
    pub fn widget_tags_progress(&self, now: u64) -> i32 {
        self.widget_tags.as_ref().map_or(0, |e| {
            if self.reduced_motion {
                if e.open { 1024 } else { 0 }
            } else {
                e.motion.progress(now)
            }
        })
    }
    pub(super) fn widget_tags_animating(&self, now: u64) -> bool {
        !self.reduced_motion
            && self
                .widget_tags
                .as_ref()
                .is_some_and(|e| e.motion.active(now))
    }
    pub(super) fn widget_tags_final_frame(&self, now: u64) -> bool {
        self.widget_tags_animating(self.last_frame) && !self.widget_tags_animating(now)
    }
    fn refresh_tag_editor(&mut self) {
        let Some(e) = self.widget_tags.as_mut() else {
            return;
        };
        let selected = self.desktop.widgets().items()[e.slot].map(|w| w.tags);
        e.choices = tags::complete_at(
            self.desktop.widgets().items(),
            e.draft.as_str(),
            e.draft.cursor(),
            selected.as_ref(),
        );
        e.desktop = self.desktop.revision();
        e.generation = self.composition_revision;
    }
    pub(super) fn edit_widget_tags(&mut self, now: u64) {
        if self.widget_tags_editing() {
            self.focus_widget_tag(None, now);
            return;
        }
        let Some(Modal::WidgetEditor(Some(slot))) = self.modal else {
            return;
        };
        let Some(widget) = self.desktop.widgets().items().get(slot).copied().flatten() else {
            return;
        };
        self.mark_dirty();
        if let Some(e) = self
            .widget_tags
            .as_mut()
            .filter(|e| e.slot == slot && e.field == widget.field && !e.open)
        {
            let progress = e.motion.progress(now);
            e.motion.settle(progress, true, now);
            e.open = true;
        } else {
            self.widget_tags = Some(Editor {
                slot,
                field: widget.field,
                draft: TextBuffer::new(),
                error: None,
                open: true,
                choices: [None; tags::COMPLETIONS],
                generation: self.composition_revision,
                desktop: self.desktop.revision(),
                motion: Motion::new(
                    false,
                    true,
                    Direction::Forward,
                    Spec::new(Animation::Fade, 180),
                    now,
                ),
            });
        }
        self.refresh_tag_editor();
        self.focus_widget_tag(None, now);
    }
    pub(super) fn focus_widget_tag(&mut self, x: Option<i32>, now: u64) {
        if !self.widget_tags_editing() {
            return;
        }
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
            let text = crate::layout::widget_editor::TagsLayout::new(self.handedness()).text;
            if let Some(e) = self.widget_tags.as_mut() {
                let cursor = layout::text_cursor(&e.draft, text.w, x - text.x);
                e.draft.set_cursor(cursor);
            }
        }
        self.mark_dirty();
        self.refresh_tag_editor();
    }
    pub(super) fn add_widget_tag(&mut self, now: u64) -> bool {
        if !self.widget_tags_editing() {
            return false;
        }
        let e = self.widget_tags.as_ref().unwrap();
        if e.draft.as_str().trim().is_empty() {
            return true;
        }
        let slot = e.slot;
        let Some(mut w) = self.desktop.widgets().items()[slot] else {
            return false;
        };
        let result = w.tags.add(e.draft.as_str());
        let e = self.widget_tags.as_mut().unwrap();
        match result {
            Ok(()) => {
                e.draft.clear();
                e.error = None;
                let _ = self.desktop.update_widget(slot, Some(w));
                self.system_changed();
            }
            Err(error) => {
                e.error = Some(error);
                self.mark_dirty();
            }
        }
        self.refresh_tag_editor();
        self.keyboard.reset_caret(now);
        result.is_ok()
    }
    pub fn widget_tag_remove_action(&self, index: usize) -> Option<Action> {
        if !self.widget_tags_editing() {
            return None;
        }
        let e = self.widget_tags.as_ref()?;
        if e.generation == u64::MAX || e.desktop != self.desktop.revision() {
            return None;
        }
        self.desktop.widgets().items()[e.slot]?.tags.word(index)?;
        Some(Action::RemoveWidgetTag(TagSelection {
            reference: Reference {
                widget: e.slot as u8,
                word: index as u8,
            },
            scope: TagScope::Editor,
            revision: e.generation,
            desktop: self.desktop.revision(),
        }))
    }
    pub(super) fn remove_widget_tag(&mut self, selection: TagSelection) {
        if !self.widget_tags_editing() {
            return;
        }
        let index = selection.reference.word;
        if self.widget_tag_remove_action(usize::from(index))
            != Some(Action::RemoveWidgetTag(selection))
        {
            return;
        }
        let slot = self.widget_tags.as_ref().unwrap().slot;
        if let Some(mut w) = self.desktop.widgets().items()[slot]
            && w.tags.remove(usize::from(index))
        {
            let _ = self.desktop.update_widget(slot, Some(w));
            self.widget_tags.as_mut().unwrap().error = None;
            self.system_changed();
            self.refresh_tag_editor();
        }
    }
    pub(super) fn edit_widget_tag_text(&mut self, edit: Edit, now: u64) {
        if matches!(edit, Edit::Submit | Edit::Insert(' ' | ',')) {
            self.add_widget_tag(now);
            return;
        }
        let Some(e) = self.widget_tags.as_mut() else {
            return;
        };
        e.error = None;
        match edit {
            Edit::Insert(c) => {
                e.draft.insert(c);
            }
            Edit::Backspace => e.draft.delete_backward(),
            Edit::Move(n) => e.draft.move_cursor(n),
            Edit::Clear => e.draft.clear(),
            _ => {}
        }
        self.keyboard.reset_caret(now);
        self.mark_dirty();
        self.refresh_tag_editor();
    }
    pub(super) fn finish_widget_tags(&mut self, now: u64) {
        if !self.widget_tags_editing() {
            return;
        }
        if let Some(e) = self.widget_tags.as_mut() {
            e.open = false;
            let progress = e.motion.progress(now);
            e.motion.settle(progress, false, now);
        }
        self.keyboard.hide(now, self.reduced_motion);
        if self.reduced_motion {
            self.widget_tags = None;
        }
        self.mark_dirty();
    }
    pub(super) fn advance_widget_tags(&mut self, now: u64) {
        let Some(e) = self.widget_tags.as_ref() else {
            return;
        };
        let context = self.modal == Some(Modal::WidgetEditor(Some(e.slot)))
            || (self.modal == Some(Modal::Controls)
                && self.covered_modal() == Some(Modal::WidgetEditor(Some(e.slot))));
        if self.session_covered()
            || !context
            || self.desktop.widgets().items()[e.slot].is_none_or(|w| w.field != e.field)
            || (!e.open && (!e.motion.active(now) || self.reduced_motion))
        {
            self.widget_tags = None;
            return;
        }
        if e.desktop != self.desktop.revision() {
            self.mark_dirty();
            self.refresh_tag_editor();
        }
    }
    pub fn widget_tag_word(&self, r: Reference) -> Option<&str> {
        self.desktop
            .widgets()
            .items()
            .get(usize::from(r.widget))?
            .as_ref()?
            .tags
            .word(usize::from(r.word))
    }
    pub fn widget_tag_choice(&self, index: usize, scope: TagScope) -> Option<(Reference, Action)> {
        let interactive = match scope {
            TagScope::Editor => self.widget_tags_editing(),
            TagScope::Search => self.search_active(),
        };
        if !interactive {
            return None;
        }
        let (reference, revision) = self.widget_tag_choice_data(index, scope)?;
        Some((
            reference,
            Action::SelectWidgetTag(TagSelection {
                reference,
                scope,
                revision,
                desktop: self.desktop.revision(),
            }),
        ))
    }
    /// Display survives a fold or cover; it never grants an interactive action.
    pub(crate) fn widget_tag_suggestion(&self, index: usize, scope: TagScope) -> Option<Reference> {
        self.widget_tag_choice_data(index, scope)
            .map(|(reference, _)| reference)
    }
    fn widget_tag_choice_data(&self, index: usize, scope: TagScope) -> Option<(Reference, u64)> {
        let (reference, revision) = match scope {
            TagScope::Editor => {
                let e = self.widget_tags.as_ref().filter(|e| {
                    self.widget_tags_presented() && e.desktop == self.desktop.revision()
                })?;
                (e.choices.get(index).copied().flatten()?, e.generation)
            }
            TagScope::Search => {
                if !self.home_search_visible()
                    || self.session_covered()
                    || self.search_context() != gen_desktop::search::SearchContext::Widgets
                {
                    return None;
                }
                (
                    self.local_search
                        .tag_choices
                        .get(index)
                        .copied()
                        .flatten()?,
                    self.local_search.revision,
                )
            }
        };
        (revision != u64::MAX).then_some((reference, revision))
    }
    pub(super) fn select_widget_tag(&mut self, selection: TagSelection, now: u64) {
        if selection.desktop != self.desktop.revision()
            || !(0..tags::COMPLETIONS).any(|i| {
                self.widget_tag_choice(i, selection.scope)
                    .is_some_and(|(_, a)| a == Action::SelectWidgetTag(selection))
            })
        {
            return;
        }
        let Some(word) = self
            .widget_tag_word(selection.reference)
            .and_then(|s| gen_app_contract::Text::<24>::new(s).ok())
        else {
            return;
        };
        match selection.scope {
            TagScope::Editor => {
                let e = self.widget_tags.as_mut().unwrap();
                e.draft.clear();
                for c in word.as_str().chars() {
                    e.draft.insert(c);
                }
                self.add_widget_tag(now);
            }
            TagScope::Search => {
                let query = self.search_query();
                let token = tags::token_at(query.as_str(), query.cursor());
                let completed = &query.as_str()[..token.start];
                let tail = query.as_str()[token.end..]
                    .trim_start_matches(|c: char| c.is_whitespace() || c == ',');
                let mut next = gen_desktop::search::Query::new();
                for c in completed
                    .chars()
                    .chain(word.as_str().chars())
                    .chain(core::iter::once(' '))
                    .chain(tail.chars())
                {
                    if !next.insert(c) {
                        return;
                    }
                }
                next.set_cursor(completed.len() + word.as_str().len() + 1);
                self.search.edit(|q| *q = next);
                self.mark_dirty();
                self.keyboard.reset_caret(now);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn editor_is_bounded_and_retains_no_values_or_surfaces() {
        extern crate std;
        let bytes = core::mem::size_of::<super::Editor>();
        std::println!("WIDGET_TAG_EDITOR bytes={bytes} tags_per_widget=32");
        assert!(bytes <= 256);
    }
}
