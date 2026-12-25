//! Deferred retirement of BSP services before the final firmware power call.
use gen_system::power::Action;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preparation {
    Pending,
    Ready,
    Failed,
}
#[derive(Default)]
pub struct Drain {
    began: Option<u64>,
    last: u64,
    polls: u16,
    terminal: Option<Preparation>,
}
impl Drain {
    /// Independent of rendering, at most one platform call per poll. A frozen
    /// clock, reversed time or stalled driver cannot authorize the handoff.
    pub fn poll(
        &mut self,
        action: Action,
        now_us: u64,
        prepare: impl FnOnce(Action, u64) -> Preparation,
    ) -> Preparation {
        if let Some(result) = self.terminal {
            return result;
        }
        let began = *self.began.get_or_insert(now_us);
        let result = if now_us < self.last
            || now_us.saturating_sub(began) >= 2_000_000
            || self.polls >= 4096
        {
            Preparation::Failed
        } else {
            self.polls += 1;
            self.last = now_us;
            prepare(action, now_us)
        };
        if result != Preparation::Pending {
            self.terminal = Some(result);
        }
        result
    }
}
const _: () = assert!(core::mem::size_of::<Drain>() <= 40);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    #[default]
    New,
    Quiescing,
    Graphics,
    Finalizing,
    Ready,
    Failed,
}

/// Ordered handoff after the service's durable acknowledgement. A board's
/// charger, GPU rail and rescue latch may share one peripheral channel; their
/// independent deadlines must not start while another owner still holds it.
#[derive(Default)]
pub struct Handoff {
    phase: Phase,
    quiescence: Drain,
    graphics: crate::display::Drain,
    finalization: Drain,
    began: u64,
    last: u64,
}
impl Handoff {
    pub fn phase(&self) -> Phase {
        self.phase
    }
    /// One bounded owner per turn: quiesce BSP services, retire graphics, then
    /// finalize the firmware handoff. Each existing two-second drain keeps its
    /// own bound; the ordered sequence is additionally limited to six seconds.
    pub fn poll<D: crate::DisplayDevice>(
        &mut self,
        action: Action,
        now_us: u64,
        display: Option<&mut D>,
        quiesce: impl FnOnce(Action, u64) -> Preparation,
        finalize: impl FnOnce(Action, u64) -> Preparation,
    ) -> Preparation {
        use gen_graphics::supervisor::Recovery;
        match self.phase {
            Phase::Ready => return Preparation::Ready,
            Phase::Failed => return Preparation::Failed,
            Phase::New => {
                self.began = now_us;
                self.last = now_us;
                self.phase = Phase::Quiescing;
            }
            _ => {}
        }
        if now_us < self.last || now_us.saturating_sub(self.began) >= 6_000_000 {
            self.phase = Phase::Failed;
            return Preparation::Failed;
        }
        self.last = now_us;
        let result = match self.phase {
            Phase::Quiescing => match self.quiescence.poll(action, now_us, quiesce) {
                Preparation::Ready => {
                    self.phase = Phase::Graphics;
                    Preparation::Pending
                }
                result => result,
            },
            Phase::Graphics => {
                match display.map_or(Recovery::Ready, |d| self.graphics.poll(d, now_us)) {
                    Recovery::Ready => {
                        self.phase = Phase::Finalizing;
                        Preparation::Pending
                    }
                    Recovery::Pending => Preparation::Pending,
                    Recovery::Unavailable => Preparation::Failed,
                }
            }
            Phase::Finalizing => self.finalization.poll(action, now_us, finalize),
            _ => unreachable!(),
        };
        match result {
            Preparation::Ready => self.phase = Phase::Ready,
            Preparation::Failed => self.phase = Phase::Failed,
            Preparation::Pending => {}
        }
        result
    }
}
// Two existing BSP drains + the existing graphics drain, timestamps and phase.
// Stack-owned once per power request; no per-frame allocation or new surface.
const _: () = assert!(core::mem::size_of::<Handoff>() <= 144);
