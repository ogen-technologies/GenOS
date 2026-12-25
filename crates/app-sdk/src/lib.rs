//! Native application SDK. No device pointers, trust operations or administrator
//! services are exposed. The kernel derives the caller from its running context.
#![no_std]
use gen_abi::syscall::*;
pub use gen_app_contract::{scene::*, *};
pub use gen_uix as uix;
pub mod segmented;
pub trait Application {
    fn on_event(&mut self, event: AppEvent, services: &mut Services) -> AppScene;
    /// Compose into the caller-owned scene when stack-constrained. Existing
    /// applications keep their return-value implementation; no ABI changes.
    fn compose(&mut self, event: AppEvent, services: &mut Services, scene: &mut AppScene) {
        *scene = self.on_event(event, services);
    }
    /// Bounded ABI 3 action: no window and no implicit navigation.
    fn invoke(
        &mut self,
        _invocation: actions::Invocation,
        _services: &mut Services,
    ) -> actions::ResultValue {
        Err(actions::Failure::Unsupported)
    }
}
pub struct Services {
    _private: (),
}
#[inline]
fn syscall(number: u64, a: usize, b: usize, c: usize) -> i64 {
    #[cfg(target_arch = "aarch64")]
    {
        let result: i64;
        // SAFETY: the OS ABI validates every pointer/range. svc preserves all
        // other registers; buffers are borrowed throughout the synchronous copy.
        unsafe {
            core::arch::asm!("svc #0",in("x8")number,inlateout("x0")a as i64=>result,in("x1")b,in("x2")c,options(nostack));
        }
        result
    }
    #[cfg(all(target_arch = "x86_64", target_os = "none"))]
    {
        let result: i64;
        unsafe {
            core::arch::asm!("int 0x80",in("r8")number,inlateout("rax")a as i64=>result,in("rdi")b,in("rsi")c,options(nostack));
        }
        result
    }
    #[cfg(not(any(
        target_arch = "aarch64",
        all(target_arch = "x86_64", target_os = "none")
    )))]
    {
        let _ = (number, a, b, c);
        ENOSYS
    }
}
impl Services {
    pub fn scroll_offset(&self) -> Result<u32, AppError> {
        match syscall(SCROLL_OFFSET, 0, 0, 0) {
            n if (0..=i32::MAX as i64).contains(&n) => Ok(n as u32),
            ENOSYS | ENODEV => Err(AppError::Unsupported),
            _ => Err(AppError::Invalid),
        }
    }
    /// Last viewport admitted by the host for this invocation. ABI 2–4 hosts
    /// return Unsupported; callers can keep their legacy 480×640 layout.
    pub fn viewport(&self) -> Result<ViewportMetrics, AppError> {
        let mut bytes = [0; 21];
        match syscall(
            VIEWPORT_METRICS,
            bytes.as_mut_ptr() as usize,
            bytes.len(),
            0,
        ) {
            n if n == bytes.len() as i64 => match AppEvent::decode(&bytes) {
                Ok(AppEvent::ViewportChanged(v)) => Ok(v),
                _ => Err(AppError::Invalid),
            },
            ENOSYS | ENODEV => Err(AppError::Unsupported),
            _ => Err(AppError::Invalid),
        }
    }
    /// Registers a channel or queues one notification for Background commit.
    /// The returned queue identity is not proof of persistence or presentation.
    pub fn notification(
        &mut self,
        command: &notifications::application::Command,
    ) -> Result<u64, AppError> {
        let mut wire = zeroize::Zeroizing::new([0; notifications::application::WIRE_BYTES]);
        let n = command.encode(&mut wire[..])?;
        match syscall(NOTIFICATION_COMMAND, wire.as_ptr() as usize, n, 0) {
            n if n > 0 => Ok(n as u64),
            error => Err(telephony_error(error)),
        }
    }
    /// Observe the background outcome for this instance's admission ticket.
    /// Queued is intentionally distinct from a durable publication.
    pub fn notification_status(
        &mut self,
        ticket: u64,
    ) -> Result<notifications::management::Receipt, AppError> {
        let value = self.notification(&notifications::application::Command::Status { ticket })?;
        notifications::management::Receipt::decode(value).ok_or(AppError::Invalid)
    }
    /// Returns an admission ticket. Read its committed Receipt before using
    /// the resulting channel generation for publication.
    pub fn notification_register(&mut self, channel: u16, label: &str) -> Result<u64, AppError> {
        self.notification(&notifications::application::Command::Register {
            channel,
            label: Text::new(label)?,
        })
    }
    pub fn notification_publish_registered(
        &mut self,
        channel: u16,
        generation: u64,
        sequence: u64,
        title: &str,
        body: &str,
    ) -> Result<u64, AppError> {
        self.notification(&notifications::application::Command::PublishRegistered {
            channel,
            generation,
            sequence,
            title: Text::new(title)?,
            body: Text::new(body)?,
        })
    }

    /// Obtain a prepared identity for one explicit action, without generating
    /// randomness or reading storage from the syscall. Persist it with the
    /// draft before submission and reuse it to reconcile an uncertain result.
    pub fn telephony_intent(&mut self) -> Result<telephony_request::IntentId, AppError> {
        let mut bytes = [0; telephony_request::INTENT_BYTES];
        match syscall(
            TELEPHONY_INTENT,
            bytes.as_mut_ptr() as usize,
            bytes.len(),
            0,
        ) {
            n if n == bytes.len() as i64 => telephony_request::IntentId::from_bytes(bytes),
            error => Err(telephony_error(error)),
        }
    }
    /// The returned value is a local admission ID, never proof of emission.
    /// An identical intent is not a second user action, even after completion.
    pub fn telephony_submit_intent(
        &mut self,
        intent: telephony_request::IntentId,
        request: &telephony_request::Request,
    ) -> Result<u64, AppError> {
        let mut bytes = zeroize::Zeroizing::new([0; telephony_request::WIRE_BYTES]);
        let n = telephony_request::Envelope::encode_request(intent, request, &mut bytes[..])?;
        match syscall(TELEPHONY_SUBMIT_INTENT, bytes.as_ptr() as usize, n, 0) {
            id if id > 0 => Ok(id as u64),
            error => Err(telephony_error(error)),
        }
    }
    pub fn telephony_intent_status(
        &mut self,
        intent: telephony_request::IntentId,
    ) -> Result<Option<telephony_request::IntentStatus>, AppError> {
        let id = intent.to_bytes();
        let mut bytes = [0; telephony_request::STATUS_BYTES];
        match syscall(
            TELEPHONY_INTENT_STATUS,
            id.as_ptr() as usize,
            bytes.as_mut_ptr() as usize,
            bytes.len(),
        ) {
            0 => Ok(None),
            n if n == bytes.len() as i64 => {
                telephony_request::IntentStatus::decode(&bytes).map(Some)
            }
            error => Err(telephony_error(error)),
        }
    }
    /// Release an unsubmitted reservation after explicit abandonment. A queued
    /// or journalled action cannot be cancelled through this operation.
    pub fn telephony_cancel_intent(
        &mut self,
        intent: telephony_request::IntentId,
    ) -> Result<(), AppError> {
        let bytes = intent.to_bytes();
        match syscall(
            TELEPHONY_CANCEL_INTENT,
            bytes.as_ptr() as usize,
            bytes.len(),
            0,
        ) {
            0 => Ok(()),
            error => Err(telephony_error(error)),
        }
    }
    /// Whether this caller already has the same unresolved request. Busy is
    /// an unavailable authenticated cache, never proof that no request exists.
    pub fn telephony_pending(
        &mut self,
        request: &telephony_request::Request,
    ) -> Result<bool, AppError> {
        let mut bytes = zeroize::Zeroizing::new([0; telephony_request::WIRE_BYTES]);
        let n = request.encode(&mut bytes[..])?;
        match syscall(TELEPHONY_PENDING, bytes.as_ptr() as usize, n, 0) {
            0 => Ok(false),
            1 => Ok(true),
            EBUSY => Err(AppError::Busy),
            ENOSYS | ENODEV => Err(AppError::Unsupported),
            EINVAL => Err(AppError::Invalid),
            _ => Err(AppError::Denied),
        }
    }
    /// Queues a request for the supervisor. This does not claim that a call
    /// connected or that an SMS was sent; radio events report those outcomes.
    pub fn telephony_submit(
        &mut self,
        request: &telephony_request::Request,
    ) -> Result<(), AppError> {
        let mut bytes = zeroize::Zeroizing::new([0; telephony_request::WIRE_BYTES]);
        let n = request.encode(&mut bytes[..])?;
        match syscall(TELEPHONY_SUBMIT, bytes.as_ptr() as usize, n, 0) {
            value if value > 0 => Ok(()),
            EBUSY => Err(AppError::Busy),
            ENOSYS | ENODEV => Err(AppError::Unsupported),
            EINVAL => Err(AppError::Invalid),
            _ => Err(AppError::Denied),
        }
    }
    pub fn action_at(&self, index: usize) -> Result<Option<actions::Descriptor>, AppError> {
        let mut bytes = [0; actions::DESCRIPTOR_BYTES];
        let n = syscall(
            ACTION_DISCOVER,
            bytes.as_mut_ptr() as usize,
            bytes.len(),
            index,
        );
        if n == 0 {
            return Ok(None);
        }
        if n < 0 || n as usize > bytes.len() {
            return Err(AppError::Denied);
        }
        actions::Descriptor::decode(&bytes[..n as usize]).map(Some)
    }
    pub fn propose_action(&mut self, request: &actions::Request) -> Result<u32, AppError> {
        let mut bytes = zeroize::Zeroizing::new([0; actions::REQUEST_BYTES]);
        let n = request.encode(&mut bytes[..])?;
        match syscall(ACTION_PROPOSE, bytes.as_ptr() as usize, n, 0) {
            n if n > 0 => u32::try_from(n).map_err(|_| AppError::Invalid),
            EBUSY => Err(AppError::Busy),
            ENOSYS => Err(AppError::Unsupported),
            _ => Err(AppError::Denied),
        }
    }
    pub fn cancel_action(&mut self, request: u32) -> Result<(), AppError> {
        if syscall(ACTION_CANCEL, request as usize, 0, 0) == 0 {
            Ok(())
        } else {
            Err(AppError::Denied)
        }
    }

    pub fn system_context(&self) -> Result<system::SystemContext, AppError> {
        let mut bytes = [0; system::CONTEXT_BYTES];
        let mut n = syscall(
            SYSTEM_CONTEXT_V2,
            bytes.as_mut_ptr() as usize,
            bytes.len(),
            0,
        );
        if n == ENOSYS {
            n = syscall(SYSTEM_CONTEXT, bytes.as_mut_ptr() as usize, bytes.len(), 0);
        }
        if n == ENOSYS {
            return Ok(system::SystemContext::default());
        }
        if n != bytes.len() as i64 {
            return Err(AppError::Denied);
        }
        system::SystemContext::decode(&bytes)
    }
    fn publish(&mut self, field: u8, kind: u8, value: &[u8]) -> Result<(), AppError> {
        if field >= 8 || value.len() > 80 {
            return Err(AppError::Invalid);
        }
        let mut wire = [0; 88];
        wire[..4].copy_from_slice(b"GDS\x02");
        wire[4] = field;
        wire[5] = kind;
        wire[6..8].copy_from_slice(&(value.len() as u16).to_le_bytes());
        wire[8..8 + value.len()].copy_from_slice(value);
        if syscall(FIELD_PUBLISH, wire.as_ptr() as usize, 8 + value.len(), 0) < 0 {
            Err(AppError::Denied)
        } else {
            Ok(())
        }
    }
    pub fn publish_text(&mut self, field: u8, value: &str) -> Result<(), AppError> {
        self.publish(field, ValueKind::Text as u8, value.as_bytes())
    }
    pub fn publish_integer(&mut self, field: u8, value: i64) -> Result<(), AppError> {
        self.publish(field, ValueKind::Integer as u8, &value.to_le_bytes())
    }
    pub fn publish_boolean(&mut self, field: u8, value: bool) -> Result<(), AppError> {
        self.publish(field, ValueKind::Boolean as u8, &[value as u8])
    }
    pub fn uptime(&self) -> u64 {
        syscall(UPTIME, 0, 0, 0).max(0) as u64
    }
    pub fn read_private(&mut self, slot: u32, out: &mut [u8]) -> Result<usize, AppError> {
        self.read_document(PRIVATE_READ, slot, out)
    }
    /// Consume the one document the user explicitly shared with this instance.
    /// No file path or other application's identity is accepted.
    pub fn read_shared_document(&mut self, out: &mut [u8]) -> Result<usize, AppError> {
        self.read_document(SHARED_READ, 0, out)
    }
    fn read_document(
        &mut self,
        operation: u64,
        slot: u32,
        out: &mut [u8],
    ) -> Result<usize, AppError> {
        let n = syscall(
            operation,
            out.as_mut_ptr() as usize,
            out.len(),
            slot as usize,
        );
        match n {
            ENOENT => Err(AppError::NotFound),
            EIO => Err(AppError::Storage),
            EACCOUNT => Err(AppError::AccountRequired),
            n if n < 0 => Err(AppError::Denied),
            n => Ok(n as usize),
        }
    }
    pub fn write_private(&mut self, slot: u32, bytes: &[u8]) -> Result<(), AppError> {
        match syscall(
            PRIVATE_WRITE,
            bytes.as_ptr() as usize,
            bytes.len(),
            slot as usize,
        ) {
            0 => Ok(()),
            EIO => Err(AppError::Storage),
            EACCOUNT => Err(AppError::AccountRequired),
            _ => Err(AppError::Denied),
        }
    }

    pub fn request_resource(&mut self, resource: Resource) -> Result<(), AppError> {
        match syscall(RESOURCE, resource.index(), 0, 0) {
            0 => Ok(()),
            ENODEV => Err(AppError::Unsupported),
            _ => Err(AppError::Denied),
        }
    }
}

fn telephony_error(value: i64) -> AppError {
    match value {
        EBUSY => AppError::Busy,
        ENOSYS | ENODEV => AppError::Unsupported,
        EINVAL => AppError::Invalid,
        EIO => AppError::Storage,
        ESTALE => AppError::StaleInstance,
        _ => AppError::Denied,
    }
}
/// Process one event and publish a bounded declarative viewport. Applications
/// keep their own state in private memory; trusted chrome is composed by the OS.
pub fn dispatch(application: &mut impl Application) -> ! {
    let mut event = zeroize::Zeroizing::new([0; EVENT_BYTES]);
    let n = syscall(EVENT_READ, event.as_mut_ptr() as usize, event.len(), 0);
    let decoded = if n > 0 && n as usize <= EVENT_BYTES {
        AppEvent::decode(&event[..(n as usize).min(EVENT_BYTES)]).unwrap_or(AppEvent::Stop)
    } else if n == 0 {
        AppEvent::Start
    } else {
        AppEvent::Stop
    };
    use zeroize::Zeroize;
    event.zeroize();
    let mut event = decoded;
    let mut scene = empty_scene();
    match event {
        AppEvent::Invoke(invocation) => {
            let mut value = actions::Completion {
                request: 0,
                result: application.invoke(invocation, &mut Services { _private: () }),
            };
            event.clear();
            let mut bytes = zeroize::Zeroizing::new([0; actions::COMPLETION_BYTES]);
            let status = value
                .encode(&mut bytes[..])
                .map(|n| syscall(ACTION_COMPLETE, bytes.as_ptr() as usize, n, 0))
                .unwrap_or(EINVAL);
            value.clear();
            bytes.zeroize();
            exit(status)
        }
        _ => application.compose(event, &mut Services { _private: () }, &mut scene),
    };
    event.clear();
    publish_scene(&scene)
}
// Serialization only reserves its wire buffer after application composition
// has returned. Keep this boundary so it cannot inflate the event stack.
#[inline(never)]
fn publish_scene(scene: &AppScene) -> ! {
    let mut encoded = [0; SCENE_BYTES];
    let result = scene
        .encode(&mut encoded)
        .map(|length| syscall(SCENE_PUBLISH, encoded.as_ptr() as usize, length, 0))
        .unwrap_or(EINVAL);
    exit(if result < 0 { result } else { 0 })
}
// Size-optimized targets can otherwise retain Default's array temporary next
// to the final 4 KiB scene for the whole invocation. This ABI boundary retires
// constructor scratch before document loading/composition on the 16 KiB stack.
#[inline(never)]
fn empty_scene() -> AppScene {
    AppScene::default()
}
pub fn exit(code: i64) -> ! {
    let _ = syscall(EXIT, code as usize, 0, 0);
    loop {
        core::hint::spin_loop();
    }
}
