use super::*;
use gen_hal::KeyCode;
pub(super) struct Capture {
    button: Button,
    px: i32,
    py: i32,
    start: usize,
    base: usize,
    time: u64,
}

impl Tab {
    fn recall(&mut self, older: bool, search: bool) {
        if self.busy() {
            return;
        }
        if self.history_index.is_none() {
            self.draft.clear();
            for c in self.line.as_str().chars() {
                self.draft.insert(c);
            }
        }
        let pos = self.history_index.unwrap_or(self.history.len());
        self.history_index = if older {
            (0..pos)
                .rev()
                .find(|i| !search || self.history[*i].contains(self.draft.as_str()))
                .or(self.history_index)
        } else {
            (pos + 1 < self.history.len()).then_some(pos + 1)
        };
        let line = self
            .history_index
            .map_or(self.draft.as_str(), |i| self.history[i].as_str());
        self.line.clear();
        for c in line.chars() {
            self.line.insert(c);
        }
    }
    fn scroll_by(&mut self, grid: Grid, delta: i32) {
        let page = self.scroll.saturating_add_signed(delta as isize);
        self.scroll = if delta > 0 {
            page.min(
                grid.lines(self)
                    .take(page + grid.rows)
                    .count()
                    .saturating_sub(grid.rows),
            )
        } else {
            page
        };
    }
}
impl UiState {
    pub(in crate::state) fn start_console(&mut self, full: bool, now: u64) {
        if self.session_covered()
            || self.lock_handoff_active(now)
            || self.project_review_visible()
            || self.project_credentials_visible()
            || self.public_calls_expanded()
            || self.action_center.active()
        {
            return;
        }
        if !self.terminal_focused() {
            self.launch_window(AppId::Terminal, None, now);
        }
        if self.terminal_focused() {
            self.terminal.full = full;
            self.system_changed()
        }
    }
    pub(super) fn exit_tab(&mut self, now: u64) -> Option<Effect> {
        self.terminal.remove(self.terminal.active);
        if let Some(i) = self.terminal.tabs.iter().position(Option::is_some) {
            self.terminal.active = i;
            self.system_changed();
            None
        } else {
            self.close_task_now(AppId::Terminal, now)
        }
    }
    pub(super) fn terminal_changed(&mut self, now: u64) {
        self.revision = self.revision.wrapping_add(1);
        let b = Grid::new(self, now).bounds;
        if self.desktop_canvas() && !self.terminal.full {
            self.mark_desktop_region(b)
        } else {
            self.mark_application_region(b)
        }
    }
    pub(in crate::state) fn terminal_key(
        &mut self,
        raw: KeyCode,
        now: u64,
    ) -> Option<Option<Effect>> {
        if self.session_covered()
            || self.project_credentials_visible()
            || self.project_review_visible()
            || self.action_center.active()
            || self.public_calls_expanded()
        {
            return None;
        }
        let mut ctrl = false;
        let mut shift = false;
        let key = if let KeyCode::Physical { code, modifiers } = raw {
            ctrl = modifiers & 48 != 0;
            shift = modifiers & 3 != 0;
            if ctrl && modifiers & 64 != 0 {
                match code {
                    20 | 60 => {
                        self.start_console(code == 60, now);
                        return Some(None);
                    }
                    59 if self.terminal_focused() => {
                        return Some(self.terminal_navigate(Nav::Desktop, now));
                    }
                    _ => {}
                }
            }
            if !self.terminal_focused() {
                return None;
            }
            if matches!(code, 104 | 109) {
                let grid = Grid::new(self, now);
                self.terminal.tab_mut()?.scroll_by(
                    grid,
                    grid.rows.max(1) as i32 * if code == 104 { 1 } else { -1 },
                );
                self.terminal_changed(now);
                return Some(None);
            }
            if matches!(code, 102 | 107) {
                let tab = self.terminal.tab_mut()?;
                tab.line.set_cursor(if code == 102 {
                    0
                } else {
                    tab.line.as_str().len()
                });
                self.terminal_changed(now);
                return Some(None);
            }
            gen_hal::input::keyboard::translate(code, modifiers, self.system.settings.keyboard)?
        } else {
            raw
        };
        if !self.terminal_focused() {
            return None;
        }
        self.note_interaction(now);
        if ctrl && let Some(ch) = key.character() {
            let ch = ch.to_ascii_lowercase();
            match (ch, shift) {
                ('t', true) => self.terminal.add(),
                ('w', _) => return Some(self.exit_tab(now)),
                ('c', true) => self.terminal_copy(),
                ('v', true) => self.terminal_paste(),
                ('l', _) => {
                    let tab = self.terminal.tab_mut()?;
                    tab.clear_display()
                }
                ('r', _) => self.terminal.tab_mut()?.recall(true, true),
                ('a', _) => {
                    self.terminal.tab_mut()?.line.set_cursor(0);
                }
                ('e', _) => {
                    let tab = self.terminal.tab_mut()?;
                    tab.line.set_cursor(tab.line.as_str().len());
                }
                ('u', _) => self.terminal.tab_mut()?.line.clear(),
                ('c', _) => self.terminal_cancel(),
                _ => {}
            }
        } else if key == KeyCode::Escape {
            if self.terminal.tab()?.busy() {
                self.terminal_cancel()
            } else if self.keyboard.visible() {
                self.keyboard.hide(now, self.reduced_motion);
                self.mark_dirty()
            } else if self.terminal.full {
                self.terminal.full = false;
                self.system_changed()
            } else {
                return Some(self.terminal_navigate(Nav::Desktop, now));
            }
        } else if !self.terminal.tab()?.busy() {
            match key {
                KeyCode::Up | KeyCode::Down => {
                    self.terminal.tab_mut()?.recall(key == KeyCode::Up, false)
                }
                KeyCode::Tab => self.terminal.submit(true),
                KeyCode::Enter => self.terminal.submit(false),
                KeyCode::Backspace => self.terminal.tab_mut()?.line.delete_backward(),
                KeyCode::Left => self.terminal.tab_mut()?.line.move_cursor(-1),
                KeyCode::Right => self.terminal.tab_mut()?.line.move_cursor(1),
                _ => {
                    if let Some(c) = key.character() {
                        self.terminal_edit(Edit::Insert(c), now);
                    }
                }
            }
        }
        self.terminal_changed(now);
        Some(None)
    }
    fn terminal_cancel(&mut self) {
        if let Some(t) = self.terminal.tab_mut() {
            t.ctrl = false;
            t.line.clear();
            t.draft.clear();
            t.history_index = None;
            t.newline();
            t.append("^C\n");
            if t.busy() {
                t.cancel()
            }
        }
    }
    fn terminal_copy(&mut self) {
        if let Some(t) = self.terminal.tab() {
            let source = t
                .selection
                .and_then(|(a, b)| t.transcript.get(a.min(b)..a.max(b)))
                .filter(|s| !s.is_empty())
                .unwrap_or(t.line.as_str());
            if source.len() <= tty::LINE {
                self.terminal.clipboard = Some(private(source));
            } else {
                self.terminal.clipboard = None;
                if let Some(t) = self.terminal.tab_mut() {
                    t.newline();
                    t.append("! Sélection trop longue. Presse-papiers vidé.\n");
                }
            }
        }
    }
    fn terminal_paste(&mut self) {
        if let Some(value) = self.terminal.clipboard.as_ref()
            && let Some(t) = self.terminal.tabs[self.terminal.active].as_mut()
            && !t.busy()
        {
            // Paste is edit-only. Never submit, even when the selection contains a newline.
            t.edit_line(
                t.line,
                value.chars().map(|c| match c {
                    '\r' | '\n' | '\t' => ' ',
                    _ => c,
                }),
            );
        }
    }
    pub(in crate::state) fn terminal_edit(&mut self, edit: Edit, now: u64) -> Option<Effect> {
        if self.terminal.tab()?.ctrl
            && let Edit::Insert(c) = edit
        {
            self.terminal.tab_mut()?.ctrl = false;
            match c.to_ascii_lowercase() {
                'c' => self.terminal_cancel(),
                'l' => {
                    let t = self.terminal.tab_mut()?;
                    t.clear_display()
                }
                'r' => self.terminal.tab_mut()?.recall(true, true),
                _ => (),
            }
        } else {
            let tab = self.terminal.tab_mut()?;
            if tab.busy() {
                return None;
            }
            tab.history_index = None;
            match edit {
                Edit::Insert(c) if tty::visible_character(c) => {
                    tab.line.insert(c);
                }
                Edit::Insert(_) => (),
                Edit::Backspace => tab.line.delete_backward(),
                Edit::Move(n) => tab.line.move_cursor(n),
                Edit::Clear => tab.line.clear(),
                Edit::Submit => self.terminal.submit(false),
            }
        }
        self.keyboard.reset_caret(now);
        self.terminal_changed(now);
        None
    }
    pub(in crate::state) fn terminal_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        if !self.terminal_focused()
            || self.keyboard.interacting()
            || self.desktop_windows_interacting()
        {
            self.terminal.capture = None;
            return None;
        }
        if !self.terminal.full
            && self.desktop_layout(AppId::Terminal).is_some()
            && !self.desktop_window_interactive(AppId::Terminal, now)
        {
            return None;
        }
        let g = Grid::new(self, now);
        let button = g.hit(&self.terminal, x, y);
        if phase == Phase::Down {
            let button = button?;
            let tab = self.terminal.tab()?;
            self.terminal.capture = Some(Capture {
                button,
                px: x,
                py: y,
                time: now,
                start: g.pos(tab, x, y),
                base: tab.scroll,
            });
            return Some(None);
        }
        let capture = self.terminal.capture.as_ref()?;
        let moved = capture.py.abs_diff(y) > 6 || capture.px.abs_diff(x) > 6;
        let mut effect = None;
        if phase == Phase::Move && capture.button == Button::Log && moved {
            let t = self.terminal.tabs[self.terminal.active].as_mut()?;
            if layout::desktop::ENABLED
                || now.saturating_sub(capture.time) > 450 && capture.base == t.scroll
            {
                t.selection = Some((capture.start, g.pos(t, x, y)));
            } else {
                t.scroll = capture.base;
                t.scroll_by(g, (y - capture.py) / geometry::ROW);
            }
        }
        if phase == Phase::Up && !moved && button == Some(capture.button) {
            match capture.button {
                Button::Tab(i) => self.terminal.active = i,
                Button::Add => self.terminal.add(),
                Button::Full => {
                    self.terminal.full = !self.terminal.full;
                    self.system_changed()
                }
                Button::Close => effect = self.exit_tab(now),
                Button::Escape => effect = self.terminal_key(KeyCode::Escape, now).flatten(),
                Button::Complete => self.terminal.submit(true),
                Button::Ctrl => {
                    let t = self.terminal.tab_mut()?;
                    t.ctrl = !t.ctrl
                }
                Button::Up => self.terminal.tab_mut()?.recall(true, false),
                Button::Down => self.terminal.tab_mut()?.recall(false, false),
                Button::Left => self.terminal.tab_mut()?.line.move_cursor(-1),
                Button::Right => self.terminal.tab_mut()?.line.move_cursor(1),
                Button::Symbol(c) => effect = self.terminal_edit(Edit::Insert(c), now),
                Button::Copy => self.terminal_copy(),
                Button::Paste => self.terminal_paste(),
                Button::Log => self.terminal.tab_mut()?.selection = None,
                Button::Line => {
                    self.keyboard.focus(now, 0, self.reduced_motion);
                    self.keyboard.show(now, self.reduced_motion);
                    self.mark_dirty()
                }
            }
        }
        if matches!(phase, Phase::Cancel | Phase::Up) {
            self.terminal.capture = None
        }
        self.terminal_changed(now);
        Some(effect)
    }
}
