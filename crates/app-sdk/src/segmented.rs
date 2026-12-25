//! ABI 6 publication: one caller-owned 32-node scratch scene is reused for all
//! segments. There is never a 128-node value or 16 KiB wire buffer on EL0's stack.
use super::*;
use gen_app_contract::scene::segmented::{BEGIN_BYTES, Begin, Segment};

pub trait Application {
    /// Process the event once; composition below may replay the declarative tree.
    fn event(&mut self, event: AppEvent, services: &mut Services) -> Result<Begin, AppError>;
    fn compose_segment(
        &mut self,
        index: u8,
        services: &mut Services,
        scene: &mut AppScene,
    ) -> Result<(), AppError>;
    fn invoke(
        &mut self,
        _invocation: actions::Invocation,
        _services: &mut Services,
    ) -> actions::ResultValue {
        Err(actions::Failure::Unsupported)
    }
}

pub struct Publisher {
    frame: Begin,
    received: u8,
    complete: bool,
}
impl Publisher {
    pub fn begin(frame: Begin) -> Result<Self, AppError> {
        let mut bytes = zeroize::Zeroizing::new([0; BEGIN_BYTES]);
        frame.encode(&mut bytes[..])?;
        status(syscall(
            SCENE_BEGIN,
            bytes.as_ptr() as usize,
            bytes.len(),
            0,
        ))?;
        Ok(Self {
            frame,
            received: 0,
            complete: false,
        })
    }
    /// `scene` is borrowed only for a synchronous bounded copy. Header bytes
    /// must be identical for every segment; host validation is authoritative.
    #[inline(never)]
    pub fn publish(&mut self, index: u8, scene: &AppScene) -> Result<(), AppError> {
        if index >= self.frame.segments || self.received & (1 << index) != 0 {
            return Err(AppError::Invalid);
        }
        let tag = Segment {
            generation: self.frame.generation,
            index,
        }
        .tag()?;
        let mut wire = zeroize::Zeroizing::new([0; SCENE_BYTES]);
        let length = scene.encode(&mut wire[..])?;
        status(syscall(
            SCENE_SEGMENT,
            wire.as_ptr() as usize,
            length,
            tag as usize,
        ))?;
        self.received |= 1 << index;
        Ok(())
    }
    pub fn commit(mut self) -> Result<(), AppError> {
        if self.received != (1 << self.frame.segments) - 1 {
            return Err(AppError::Invalid);
        }
        status(syscall(SCENE_COMMIT, self.frame.generation as usize, 0, 0))?;
        self.complete = true;
        Ok(())
    }
}
impl Drop for Publisher {
    fn drop(&mut self) {
        if !self.complete {
            let _ = syscall(SCENE_ABORT, self.frame.generation as usize, 0, 0);
        }
    }
}
fn status(result: i64) -> Result<(), AppError> {
    if result == 0 {
        Ok(())
    } else {
        Err(super::telephony_error(result))
    }
}
#[inline(never)]
fn read_event() -> AppEvent {
    let mut bytes = zeroize::Zeroizing::new([0; EVENT_BYTES]);
    let count = syscall(EVENT_READ, bytes.as_mut_ptr() as usize, bytes.len(), 0);
    if count == 0 {
        AppEvent::Start
    } else if count > 0 && count as usize <= EVENT_BYTES {
        AppEvent::decode(&bytes[..count as usize]).unwrap_or(AppEvent::Stop)
    } else {
        AppEvent::Stop
    }
}
/// Uses the same event/result/action protocol as the legacy dispatcher.
pub fn dispatch(application: &mut impl Application) -> ! {
    let mut event = read_event();
    let mut services = Services { _private: () };
    if let AppEvent::Invoke(invocation) = event {
        let mut completion = actions::Completion {
            request: 0,
            result: application.invoke(invocation, &mut services),
        };
        event.clear();
        let mut bytes = zeroize::Zeroizing::new([0; actions::COMPLETION_BYTES]);
        let result = completion
            .encode(&mut bytes[..])
            .map(|n| syscall(ACTION_COMPLETE, bytes.as_ptr() as usize, n, 0))
            .unwrap_or(EINVAL);
        completion.clear();
        exit(result)
    }
    let frame = application.event(event, &mut services);
    event.clear();
    let result = frame.and_then(|frame| compose(application, &mut services, frame));
    exit(if result.is_ok() { 0 } else { EINVAL })
}
#[inline(never)]
fn compose(
    application: &mut impl Application,
    services: &mut Services,
    frame: Begin,
) -> Result<(), AppError> {
    let mut publisher = Publisher::begin(frame)?;
    let mut scene = super::empty_scene();
    for index in 0..frame.segments {
        scene.clear();
        let result = application
            .compose_segment(index, services, &mut scene)
            .and_then(|_| publisher.publish(index, &scene));
        scene.clear();
        result?;
    }
    publisher.commit()
}
