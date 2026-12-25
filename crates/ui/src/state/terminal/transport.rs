//! Bridge between the trusted UI and the bounded supervisor mailboxes.
//! The caller owns dispatch. Replies are matched to one session, tab and job.
use super::*;

impl UiState {
    /// Called by the trusted adapter once per normal client turn. No timer for idle tabs.
    pub fn terminal_poll(
        &mut self,
        epoch: u64,
        gpu: bool,
        mut submit: impl FnMut(Box<Request>, tty::Environment) -> bool,
        now: u64,
    ) {
        if self.terminal.epoch != epoch {
            if self.terminal.epoch != 0 && self.terminal_private() {
                self.revoke_terminal();
                if self.workspace.task(AppId::Terminal).is_some() {
                    self.terminal.add();
                    self.system_changed()
                }
            }
            self.terminal.epoch = epoch;
        }
        if self.terminal.startup && !self.session_covered() && !self.lock_handoff_active(now) {
            self.terminal.startup = false;
            self.start_console(true, now);
        }
        if self.terminal.out.is_none()
            && self.terminal.retire.iter().all(Option::is_none)
            && !self
                .terminal
                .tabs
                .iter()
                .flatten()
                .any(|t| t.job == Job::CancelQueued)
        {
            return;
        }
        let env = tty::Environment {
            gpu,
            energy: self.energy_saver(),
            power: self.power_capabilities(),
            open_tabs: self.terminal.tabs.iter().flatten().count() as u8,
            battery: self.status.battery_percent,
            millivolts: self.status.battery_millivolts,
            external_power: self.status.external_power,
            utc: self.status.utc_seconds,
            frame_us: self.status.cpu_frame.map(|s| s.timing.render_us),
        };
        for slot in &mut self.terminal.retire {
            if let Some(ticket) = *slot {
                if !submit(
                    Box::new(Request {
                        ticket,
                        input: Input::Close,
                    }),
                    env,
                ) {
                    return;
                }
                *slot = None;
            }
        }
        for i in 0..tty::TABS {
            let Some(tab) = self.terminal.tabs[i]
                .as_deref_mut()
                .filter(|t| t.job == Job::CancelQueued)
            else {
                continue;
            };
            let ticket = tab.ticket;
            if let Some(r) = self.terminal.out.take_if(|r| r.ticket == ticket)
                && matches!(r.input, Input::Execute(_) | Input::Complete(_))
            {
                // Ctrl+C beat dispatch. No service slot knows this ticket yet.
                self.terminal_reply(ticket, Response::Done(130), "", now);
                continue;
            }
            // An unsent Authorize is dropped too, but its challenge is live.
            if !submit(
                Box::new(Request {
                    ticket: tab.ticket,
                    input: Input::Cancel,
                }),
                env,
            ) {
                return;
            }
            tab.job = Job::Cancelling;
        }
        if let Some(r) = self.terminal.out.take() {
            let t = r.ticket;
            let authorizing = matches!(r.input, Input::Authorize(_));
            let sent = submit(r, env);
            if !sent {
                self.terminal_reply(t, Response::Error, "Service occupé.", now);
            }
            if authorizing {
                if let Some(tab) = &mut self.terminal.tabs[usize::from(t.tab)]
                    && tab.ticket == t
                    && tab.job == Job::Review
                {
                    // Retry only cancellation, never the secret.
                    tab.job = if sent {
                        Job::Authorizing
                    } else {
                        Job::CancelQueued
                    };
                }
            } else if !sent {
                self.terminal_reply(t, Response::Done(1), "", now);
            }
        }
    }
    pub fn terminal_reply(&mut self, t: Ticket, response: Response, value: &str, now: u64) {
        let i = usize::from(t.tab);
        let focused = self.terminal_focused() && i == self.terminal.active;
        let Some(tab) = self.terminal.tabs.get_mut(i).and_then(|t| t.as_deref_mut()) else {
            return;
        };
        if tab.ticket != t || !tab.busy() {
            return;
        }
        let response = if matches!(tab.job, Job::Cancelling | Job::CancelQueued) {
            match response {
                Response::Done(_) | Response::Navigate(_) => Response::Done(130),
                _ => return,
            }
        } else if let Response::Navigate(nav) = response
            && (tab.job == Job::Review || nav.administrative() != (tab.job == Job::Authorizing))
        {
            Response::Done(126)
        } else {
            response
        };
        let was_review = self.terminal.auth == Some(t);
        match response {
            Response::Output => tab.append(value),
            Response::Completion => tab.set_line(value),
            Response::Error => {
                tab.newline();
                tab.append("! ");
                tab.append(value);
                tab.newline()
            }
            Response::Clear => tab.clear_display(),
            Response::Review if tab.job != Job::Running => return,
            Response::Review => {
                if !focused || !tty::reviewable(&tab.review) || self.terminal.auth.is_some() {
                    tab.cancel();
                } else {
                    tab.job = Job::Review;
                    self.terminal.auth = Some(t);
                    self.keyboard.blur();
                    self.begin_system_view(
                        setup::Purpose::Terminal,
                        gen_system::setup::Stage::Authenticate,
                        now,
                    );
                }
            }
            Response::Done(code) => {
                tab.newline();
                tab.code = code;
                tab.job = Job::Idle;
                tab.review = private("");
                if !value.is_empty() {
                    tab.cwd = private(value)
                }
                self.terminal.out.take_if(|r| r.ticket == t);
                if was_review && self.system.purpose == setup::Purpose::Terminal {
                    // Expiry is asynchronous. Erase immediately, dismiss only on Back.
                    self.invalidate_terminal_review();
                }
            }
            Response::Navigate(nav) => {
                tab.job = Job::Idle;
                tab.review = private("");
                tab.code = if focused { 0 } else { 130 };
                if focused {
                    self.terminal.effect = self.terminal_navigate(nav, now);
                }
            }
        }
        if was_review || matches!(response, Response::Review | Response::Navigate(_)) {
            self.system_changed();
        } else if self.workspace.task(AppId::Terminal).is_some() {
            self.terminal_changed(now);
        }
    }
}
