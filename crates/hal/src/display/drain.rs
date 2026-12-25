//! Final display retirement after the service has durably closed its session.
//! The supervisor stops composing while this bounded owner drains the device.
use crate::DisplayDevice;
use gen_graphics::supervisor::Recovery;

#[derive(Clone, Copy, Default)]
enum State {
    #[default]
    New,
    Waiting,
    Ready,
    Failed,
}
#[derive(Default)]
pub struct Drain {
    state: State,
    began: u64,
    last: u64,
}
impl Drain {
    /// Two seconds independent of graphics profile, with no wait/allocation.
    /// Ready requires the driver's DMA retirement proof. An unavailable
    /// display cannot authorize an uncertain power-off through CPU fallback.
    pub fn poll(&mut self, display: &mut impl DisplayDevice, now_us: u64) -> Recovery {
        if matches!(self.state, State::Ready) {
            return Recovery::Ready;
        }
        if matches!(self.state, State::Failed) {
            return Recovery::Unavailable;
        }
        if matches!(self.state, State::New) {
            self.began = now_us;
            self.last = now_us;
            display.set_power(super::Power {
                on: false,
                brightness: 0,
            });
            let result = if display.display_failed() {
                Recovery::Unavailable
            } else if let Some(graphics) = display.graphics() {
                graphics.begin_recovery()
            } else if display.cpu_available() {
                Recovery::Ready
            } else {
                Recovery::Unavailable
            };
            return self.record(result);
        }
        if now_us < self.last
            || now_us.saturating_sub(self.began) >= 2_000_000
            || display.display_failed()
        {
            return self.record(Recovery::Unavailable);
        }
        self.last = now_us;
        // Drivers may advance their fence/CPU-presenter handoff in service().
        // Rendering is frozen, so its usual refresh caller is intentionally
        // absent. Keep this bounded device work alive while retiring.
        display.service();
        if display.display_failed() {
            return self.record(Recovery::Unavailable);
        }
        let result = display.recover_graphics();
        self.record(result)
    }
    fn record(&mut self, result: Recovery) -> Recovery {
        self.state = match result {
            Recovery::Ready => State::Ready,
            Recovery::Pending => State::Waiting,
            Recovery::Unavailable => State::Failed,
        };
        result
    }
}
