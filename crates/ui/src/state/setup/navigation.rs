use super::*;
impl UiState {
    pub(in crate::state) fn setup_next(&mut self, now: u64) -> Option<Effect> {
        if self.system.busy() || self.terminal_review_expired() {
            return None;
        }
        if self.system.purpose == Purpose::Unlock && self.authentication_retry_seconds(now) > 0 {
            return None;
        }
        let s = &mut self.system;
        s.message_at = now;
        s.message = Message::None;
        match s.stage {
            Stage::Welcome => s.stage = Stage::Language,
            Stage::Language => s.stage = Stage::Keyboard,
            Stage::Keyboard => s.stage = Stage::TimeZone,
            Stage::TimeZone if s.purpose == Purpose::Regional => {
                s.stage = Stage::Finishing;
                let settings = s.settings;
                self.setup_arrived(now, false);
                return Some(Effect::System(Command::Save(settings)));
            }
            Stage::TimeZone => {
                s.method = Method::Pattern;
                s.stage = Stage::Method;
            }
            Stage::Method => {
                s.method = Method::Pattern;
                s.stage = Stage::Credential;
            }
            Stage::RecoveryInput => {
                if s.input.as_bytes().len() != 72 {
                    s.message = Message::Length;
                    self.system_changed();
                    return None;
                }
                s.previous = s.input.take();
                s.method = Method::Pattern;
                s.stage = Stage::Method;
            }
            Stage::Authenticate | Stage::Credential | Stage::Confirm => {
                if s.method.validate(s.input.as_bytes()).is_err() {
                    s.message = Message::Length;
                    self.system_changed();
                    return None;
                }
                if s.purpose == Purpose::Terminal {
                    let secret = s.input.take();
                    self.terminal_auth(Some(secret), now);
                    return None;
                }
                if s.stage == Stage::Authenticate {
                    s.previous = s.input.take();
                    s.method = Method::Pattern;
                    s.stage = Stage::Method;
                    self.setup_arrived(now, false);
                    return None;
                }
                if s.purpose == Purpose::Unlock {
                    s.pending = s.input.take();
                    return self.submit_authentication(now);
                }
                if s.stage == Stage::Credential {
                    s.confirm = s.input.take();
                    s.stage = Stage::Confirm;
                } else if !s.confirm.matches(&s.input) {
                    s.input.clear();
                    s.feedback.clear_response();
                    s.message = Message::Mismatch;
                } else {
                    s.confirm.clear();
                    s.pending = s.input.take();
                    s.stage = Stage::Creating;
                    let command = match s.purpose {
                        Purpose::Install => Command::Provision(s.method, s.settings),
                        Purpose::Change => Command::Change(s.method),
                        Purpose::Recover => Command::Recover(s.method),
                        Purpose::Terminal
                        | Purpose::Regional
                        | Purpose::Unlock
                        | Purpose::Account => return None,
                    };
                    self.setup_arrived(now, false);
                    return Some(Effect::System(command));
                }
            }
            Stage::Recovery if s.recovery.as_bytes().len() != 72 => return None,
            Stage::Recovery => {
                s.stage = Stage::RecoveryConfirm;
                s.input.clear();
            }
            Stage::RecoveryConfirm => {
                // Six final hex characters confirm that the recovery code was
                // recorded. No secret ever enters ordinary copyable text data.
                if s.input.as_bytes() != s.recovery.as_bytes().get(66..).unwrap_or(&[])
                    || s.input.as_bytes().len() != 6
                {
                    s.message = Message::Mismatch;
                    self.system_changed();
                    return None;
                } else {
                    s.input.clear();
                    s.recovery.clear();
                    s.stage = Stage::Account;
                }
            }
            Stage::Account if s.account_page == AccountPage::Choices => {
                if s.purpose == Purpose::Account {
                    s.visible = false;
                    self.system_changed();
                    return None;
                }
                s.stage = Stage::Finishing;
                self.setup_arrived(now, false);
                return Some(Effect::System(Command::Complete));
            }
            Stage::EndSession => {
                let command = if s.session == gen_system::account::Session::Guest {
                    Command::EndGuestSession
                } else {
                    Command::SignOut
                };
                s.stage = Stage::Finishing;
                self.setup_arrived(now, false);
                return Some(Effect::System(command));
            }
            Stage::Account if !s.cloud_available => return None,
            Stage::Account => {
                if s.account_page == AccountPage::Code
                    && !(4..=12).contains(&s.input.as_bytes().len())
                {
                    s.message = Message::Length;
                    self.system_changed();
                    return None;
                }
                s.previous.clear();
                let mut address = crate::components::Text::default();
                use core::fmt::Write;
                let _ = write!(
                    address,
                    "{}@{}",
                    s.account_name.as_str(),
                    gen_system::account::DOMAIN
                );
                if !gen_system::account::valid_address(address.as_str()) {
                    s.message = Message::InvalidAddress;
                    self.system_changed();
                    return None;
                }
                for byte in address.as_str().bytes() {
                    let _ = s.previous.push(byte);
                }
                let intent = match s.account_page {
                    AccountPage::SignIn => gen_system::account::Intent::RequestCode,
                    AccountPage::Register => gen_system::account::Intent::Register,
                    _ => {
                        s.pending = s.input.take();
                        gen_system::account::Intent::VerifyCode
                    }
                };
                s.account_pending = true;
                self.system_changed();
                return Some(Effect::System(Command::Account(intent)));
            }
            _ => {}
        }
        self.setup_arrived(now, false);
        None
    }
    pub(super) fn setup_back(&mut self, now: u64) -> Option<Effect> {
        if self.system.purpose == Purpose::Terminal {
            self.terminal_auth(None, now);
            return None;
        }
        if self.system.purpose == Purpose::Unlock && self.system.can_back() {
            return self.cancel_authentication(now);
        }
        let s = &mut self.system;
        if !s.can_back() {
            return None;
        }
        let cancel = s.stage == Stage::Account && s.account_page != AccountPage::Choices;
        if (s.purpose == Purpose::Account
            && s.stage == Stage::Account
            && s.account_page == AccountPage::Choices)
            || (s.purpose == Purpose::Regional && s.stage == Stage::Language)
            || s.purpose == Purpose::Unlock
            || s.stage == Stage::Authenticate
            || s.stage == Stage::RecoveryInput
        {
            if s.purpose == Purpose::Regional {
                s.settings = s.regional_baseline;
                self.keyboard.set_layout(s.settings.keyboard);
            }
            s.method = s.original_method;
            s.visible = false;
            s.clear_secrets();
            if self.device.screen == DeviceScreen::Challenge {
                self.device.screen = DeviceScreen::Locked;
            }
        } else if s.stage == Stage::EndSession {
            s.stage = Stage::Account;
        } else if s.stage == Stage::Method
            && matches!(s.purpose, Purpose::Change | Purpose::Recover)
        {
            s.previous.clear();
            s.method = s.original_method;
            s.stage = if s.purpose == Purpose::Change {
                Stage::Authenticate
            } else {
                Stage::RecoveryInput
            };
        } else if s.stage == Stage::Account && s.account_page != AccountPage::Choices {
            s.account_page = AccountPage::Choices;
        } else {
            s.stage = s.stage.previous();
        }
        s.input.clear();
        s.confirm.clear();
        s.pattern.clear();
        s.message = Message::None;
        if self.system.visible {
            self.setup_arrived(now, true);
        } else {
            self.keyboard.blur();
            self.system_changed();
        }
        if cancel {
            Some(Effect::System(Command::Account(
                gen_system::account::Intent::Cancel,
            )))
        } else {
            None
        }
    }
}
