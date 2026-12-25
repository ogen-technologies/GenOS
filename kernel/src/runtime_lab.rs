//! Explicit qualification of the normal UI/service power path.
use crate::{interface::Interface, platform, timer};
use gen_hal::Platform;
use ogen_device_lab_agent::runtime::Episode;

pub struct Run {
    began: u64,
    episode: Episode,
    failed: bool,
    closing: bool,
}
impl Run {
    pub fn new() -> Self {
        Self {
            began: timer::microseconds(),
            episode: if platform::Active::qualification_extended()
                && !platform::Active::qualification_fast()
            {
                Episode::extended()
            } else {
                Episode::default()
            },
            failed: false,
            closing: false,
        }
    }
    pub fn poll(&mut self, ui: &mut Interface, shell: &gen_shell::Shell) -> bool {
        if self.failed {
            return self.close(ui, shell);
        }
        let elapsed = timer::microseconds().saturating_sub(self.began);
        if platform::Active::maintenance_failed() {
            platform::Active::qualification_failed(
                ogen_device_lab_agent::runtime::Failure::DeviceRetirement as u8,
                elapsed,
            );
            return self.fail(ui, shell);
        }
        match self.episode.poll(elapsed) {
            Ok(Some(step)) => {
                let event = step as u8 + 1;
                let step = if platform::Active::qualification_charge_only()
                    && step == ogen_device_lab_agent::runtime::Step::Restart
                {
                    ogen_device_lab_agent::runtime::Step::Shutdown
                } else {
                    step
                };
                if let Err(why) = ui.qualification_step(step, shell) {
                    platform::Active::qualification_failed(why as u8, elapsed);
                    return self.fail(ui, shell);
                }
                platform::Active::qualification_event(event, elapsed);
                true
            }
            Ok(None) => true,
            Err(why) => {
                platform::Active::qualification_failed(why as u8, elapsed);
                self.fail(ui, shell)
            }
        }
    }
    fn fail(&mut self, ui: &mut Interface, shell: &gen_shell::Shell) -> bool {
        if !platform::Active::qualification_charge_only() {
            return false;
        }
        self.failed = true;
        self.close(ui, shell)
    }
    fn close(&mut self, ui: &mut Interface, shell: &gen_shell::Shell) -> bool {
        if self.closing {
            // Keep observing the real handshake. A later timeout/storage
            // failure must reach terminal diagnostics, not wait forever after
            // the initial "preparing" response. Never issue a second request.
            return ui.qualification_power_preparing();
        }
        match ui.qualification_abort(shell) {
            Ok(issued) => {
                self.closing = issued;
                true
            }
            Err(_) => false,
        }
    }
}
