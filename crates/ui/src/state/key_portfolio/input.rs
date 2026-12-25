//! Bounded device enrollment fields, using the shared native input method.
use super::*;
impl UiState {
    pub(crate) fn key_portfolio_editing(&self) -> bool {
        self.in_key_portfolio()
            && self.key_portfolio.pending.is_none()
            && self.portfolio_enrollment_allowed()
            && matches!(self.key_portfolio.view, View::Form(_))
            && self.key_portfolio.focus.is_some()
    }
    pub(crate) fn key_portfolio_submit_enabled(&self) -> bool {
        self.key_portfolio_editing()
            && self.portfolio_enrollment_allowed()
            && self.portfolio_form_valid()
    }
    pub(super) fn portfolio_form_valid(&self) -> bool {
        match self.key_portfolio.view {
            View::Form(Form::Begin) => {
                !self.key_portfolio.input.as_str().trim().is_empty()
                    && gen_system::account::valid_address(self.key_portfolio.address.as_str())
            }
            View::Form(Form::Review) => {
                let code = self.key_portfolio.input.as_str();
                code.len() == 32
                    && code
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            }
            _ => false,
        }
    }
    pub(super) fn portfolio_enrollment_command(&self) -> Option<model::Command> {
        if !self.portfolio_form_valid() {
            return None;
        }
        match self.key_portfolio.view {
            View::Form(Form::Begin) => {
                let label = self.key_portfolio.input.as_str().trim();
                let mut address = TextBuffer::<86>::new();
                // Normalize the public account alias, never a secret credential.
                for c in self.key_portfolio.address.as_str().chars() {
                    address.insert(c.to_ascii_lowercase());
                }
                Some(model::Command::BeginEnrollment {
                    label: Text::new(label).ok()?,
                    address: Text::new(address.as_str()).ok()?,
                })
            }
            View::Form(Form::Review) => {
                let code = self.key_portfolio.input.as_str();
                Some(model::Command::ReviewEnrollment {
                    code: Text::new(code).ok()?,
                })
            }
            _ => None,
        }
    }
    pub(crate) fn edit_key_portfolio(&mut self, edit: Edit, now: u64) -> Option<Effect> {
        if !self.key_portfolio_editing() {
            return None;
        }
        if edit == Edit::Submit {
            return self.key_portfolio_action(Control::SubmitEnrollment, now);
        }
        let review = self.key_portfolio.view == View::Form(Form::Review);
        match self.key_portfolio.focus {
            Some(0) => match edit {
                Edit::Insert(c)
                    if !review
                        || self.key_portfolio.input.as_str().len() < 32
                            && (c.is_ascii_digit() || ('a'..='f').contains(&c)) =>
                {
                    self.key_portfolio.input.insert(c);
                }
                Edit::Backspace => self.key_portfolio.input.delete_backward(),
                Edit::Move(n) => self.key_portfolio.input.move_cursor(n),
                Edit::Clear => self.key_portfolio.input.clear(),
                _ => {}
            },
            Some(1) => match edit {
                Edit::Insert(c) => {
                    self.key_portfolio.address.insert(c);
                }
                Edit::Backspace => self.key_portfolio.address.delete_backward(),
                Edit::Move(n) => self.key_portfolio.address.move_cursor(n),
                Edit::Clear => self.key_portfolio.address.clear(),
                Edit::Submit => {}
            },
            _ => return None,
        }
        self.keyboard.reset_caret(now);
        self.mark_dirty();
        None
    }
    pub(crate) fn key_portfolio_input(&self, index: u8) -> Option<(&str, usize, bool)> {
        let View::Form(form) = self.key_portfolio.view else {
            return None;
        };
        let (text, cursor) = match index {
            0 => (
                self.key_portfolio.input.as_str(),
                self.key_portfolio.input.cursor(),
            ),
            1 if form == Form::Begin => (
                self.key_portfolio.address.as_str(),
                self.key_portfolio.address.cursor(),
            ),
            _ => return None,
        };
        Some((text, cursor, self.key_portfolio.focus == Some(index)))
    }
}
