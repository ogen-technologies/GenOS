//! Four resident private EL0 images; all application identities come from the
//! trusted registry. A bounded invocation cannot monopolize the supervisor.
use crate::{memory, platform, timer};
use core::{
    fmt::Write,
    ptr,
    sync::atomic::{AtomicPtr, Ordering},
};
use gen_abi::{IMAGE_BASE, IMAGE_SIZE, Image, STACK_SIZE, STACK_TOP, syscall::*};
use gen_app_contract::{
    AppInstanceId, RESIDENT_CAPACITY,
    scene::{AppEvent, AppScene, EVENT_BYTES, SCENE_BYTES},
};
use gen_policy::{App, Resource};
use gen_shell::{NOTE_CAPACITY, ServiceError, Shell};
mod segmented;
static ELF: &[u8] = include_bytes!(env!("GEN_OS_USER_ELF"));
static BUILTIN_ELF: &[u8] = include_bytes!(env!("GEN_OS_APPS_ELF"));
#[repr(C, align(4096))]
struct Backing {
    image: [u8; IMAGE_SIZE],
    stack: [u8; STACK_SIZE],
}
static mut BACKING: [Backing; RESIDENT_CAPACITY] = [const {
    Backing {
        image: [0; IMAGE_SIZE],
        stack: [0; STACK_SIZE],
    }
}; RESIDENT_CAPACITY];
#[unsafe(no_mangle)]
static mut USER_RETURN_SP: usize = 0;
static ACTIVE: AtomicPtr<Context> = AtomicPtr::new(ptr::null_mut());
#[cfg(feature = "el0-selftest")]
pub(crate) fn user_active() -> bool {
    !ACTIVE.load(Ordering::Acquire).is_null()
}
#[cfg(target_arch = "aarch64")]
#[repr(C)]
pub struct Frame {
    pub registers: [u64; 32],
    pub pc: u64,
    pub status: u64,
    pub sp: u64,
    _pad: u64,
}
#[cfg(target_arch = "aarch64")]
const _: () = assert!(core::mem::size_of::<Frame>() == 288);
#[cfg(target_arch = "x86_64")]
#[repr(C, align(16))]
pub struct Frame {
    pub registers: [u64; 32],
    pub pc: u64,
    pub status: u64,
    pub flags: u64,
    pub sp: u64,
    pub ss: u64,
}
#[cfg(target_arch = "x86_64")]
const _: () = assert!(core::mem::size_of::<Frame>() == 304);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Exit(i64),
    Fault {
        syndrome: u64,
        pc: u64,
        address: u64,
    },
    Timeout,
}
impl Frame {
    pub fn kernel(entry: usize, argument: usize) -> Self {
        let mut registers = [0; 32];
        #[cfg(target_arch = "aarch64")]
        {
            registers[0] = argument as u64;
        }
        #[cfg(target_arch = "x86_64")]
        {
            registers[1] = argument as u64;
        }
        Self {
            registers,
            pc: entry as u64,
            #[cfg(target_arch = "aarch64")]
            status: 0x345,
            #[cfg(target_arch = "x86_64")]
            status: 8,
            #[cfg(target_arch = "x86_64")]
            flags: 0x202,
            #[cfg(target_arch = "x86_64")]
            ss: 0x10,
            sp: 0,
            #[cfg(target_arch = "aarch64")]
            _pad: 0,
        }
    }
}
struct Context {
    caller: App,
    shell: *mut Shell,
    image: *const Image,
    deadline: u64,
    epoch: u64,
    outcome: Outcome,
    runtime: *mut gen_runtime::Runtime<platform::Block>,
    volatile: *mut gen_runtime::volatile::VolatileStorage,
    instance: Option<AppInstanceId>,
    event: Option<AppEvent>,
    viewport: Option<gen_app_contract::scene::ViewportMetrics>,
    scroll_offset: u32,
    scene: Option<AppScene>,
    scene_set: Option<gen_app_contract::scene::segmented::SceneSet>,
    segments: Option<gen_app_contract::scene::segmented::Assembler>,
    operations: u8,
    execution: Option<gen_runtime::actions::Execution>,
    completion: Option<gen_app_contract::actions::ResultValue>,
    review: Option<gen_app_contract::actions::ReviewView>,
}
struct Resident {
    caller: App,
    artifact: [u8; 32],
    instance: Option<AppInstanceId>,
    verified: Option<gen_runtime::ExecutableReceipt>,
    vectors: Option<gen_app_contract::vector::Assets>,
    image: Image,
    used: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageSource {
    Verified,
    Resident,
}
pub struct Tasks {
    pub presentations: gen_runtime::presentation::Presentations,
    residents: [Option<Resident>; RESIDENT_CAPACITY],
    clock: u64,
    scene: Option<AppScene>,
    scene_set: Option<gen_app_contract::scene::segmented::SceneSet>,
    volatile: gen_runtime::volatile::VolatileStorage,
    action_review: Option<gen_app_contract::actions::ReviewView>,
    action_completion: Option<(
        gen_runtime::actions::Execution,
        gen_app_contract::actions::ResultValue,
    )>,
}
unsafe extern "C" {
    fn enter_user(entry: usize, stack: usize, mode: u64, argument: u64);
}
impl Tasks {
    pub fn communication(
        &self,
        shell: &Shell,
        command: gen_app_contract::communication::Command,
    ) -> Result<gen_app_contract::communication::Projection, gen_app_contract::AppError> {
        self.volatile.communication(shell.applications(), command)
    }
    /// # Safety
    /// Initialize once on CPU0, while no user task or user copy is active.
    pub unsafe fn new() -> Result<Self, gen_abi::ElfError> {
        parse_image(ELF)?;
        parse_image(BUILTIN_ELF)?;
        let mut tasks = Self {
            presentations: Default::default(),
            residents: [const { None }; RESIDENT_CAPACITY],
            clock: 0,
            scene: None,
            scene_set: None,
            volatile: gen_runtime::volatile::VolatileStorage::default(),
            action_review: None,
            action_completion: None,
        };
        unsafe {
            tasks.reset();
        }
        Ok(tasks)
    }
    /// # Safety
    /// No task or user copy may be active. All existing app memory is erased.
    pub unsafe fn reset(&mut self) {
        self.action_review = None;
        if let Some((_, Ok(Some(value)))) = &mut self.action_completion {
            value.clear();
        }
        self.action_completion = None;
        self.clear_residents();
        self.volatile.clear();
    }
    /// Close executable state while preserving the session's private storage.
    pub fn clear_residents(&mut self) {
        assert!(
            ACTIVE.load(Ordering::Acquire).is_null(),
            "active EL0 eviction"
        );
        unsafe {
            memory::deactivate_user();
            ptr::write_bytes((&raw mut BACKING).cast::<Backing>(), 0, RESIDENT_CAPACITY);
        }
        self.residents = [const { None }; RESIDENT_CAPACITY];
        self.presentations.clear();
        if let Some(scene) = self.scene.as_mut() {
            scene.clear();
        }
        self.scene = None;
        self.scene_set = None;
    }
    pub fn evict(&mut self, caller: App) {
        assert!(
            ACTIVE.load(Ordering::Acquire).is_null(),
            "active EL0 eviction"
        );
        for (index, slot) in self.residents.iter_mut().enumerate() {
            if slot
                .as_ref()
                .is_some_and(|resident| resident.caller == caller)
            {
                // No EL0 or user mapping is live between invocations.
                unsafe { ptr::write_bytes((&raw mut BACKING).cast::<Backing>().add(index), 0, 1) };
                *slot = None;
            }
        }
        if let Some(scene) = self.scene.as_mut() {
            scene.clear();
        }
        self.scene = None;
        self.scene_set = None;
    }
    fn load(
        &mut self,
        caller: App,
        artifact: [u8; 32],
        instance: Option<AppInstanceId>,
        elf: &[u8],
    ) -> Result<usize, gen_abi::ElfError> {
        self.clock = self.clock.saturating_add(1);
        if let Some(i) = self.residents.iter().position(|r| {
            r.as_ref().is_some_and(|r| {
                r.caller == caller && r.artifact == artifact && r.instance == instance
            })
        }) {
            self.residents[i].as_mut().expect("resident").used = self.clock;
            return Ok(i);
        }
        let image = parse_image(elf)?;
        let index = self
            .residents
            .iter()
            .position(|r| r.as_ref().is_some_and(|r| r.caller == caller))
            .or_else(|| self.residents.iter().position(Option::is_none))
            .unwrap_or_else(|| {
                self.residents
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, r)| r.as_ref().map(|r| r.used))
                    .map_or(0, |(i, _)| i)
            });
        // SAFETY: exclusive Tasks owner, no EL0 active, ELF segments were checked.
        unsafe {
            let backing = (&raw mut BACKING).cast::<Backing>().add(index);
            ptr::write_bytes(backing, 0, 1);
            let target = ptr::addr_of_mut!((*backing).image).cast::<u8>();
            for segment in image.segments() {
                ptr::copy_nonoverlapping(
                    elf.as_ptr().add(segment.offset),
                    target.add(segment.address - IMAGE_BASE),
                    segment.file_size,
                );
            }
            memory::publish_code(target as usize, IMAGE_SIZE);
        }
        self.residents[index] = Some(Resident {
            caller,
            artifact,
            instance,
            verified: None,
            vectors: None,
            image,
            used: self.clock,
        });
        Ok(index)
    }
    pub fn run(&mut self, shell: &mut Shell, caller: App, mode: u64, argument: u64) -> Outcome {
        let Ok(index) = self.load(caller, [0; 32], None, ELF) else {
            return Outcome::Exit(EINVAL);
        };
        self.invoke(
            shell,
            index,
            mode,
            argument,
            ptr::null_mut(),
            None,
            None,
            None,
        )
    }
    #[cfg(feature = "el0-selftest")]
    pub(crate) fn run_segmented_probe(
        &mut self,
        shell: &mut Shell,
        instance: AppInstanceId,
        argument: u64,
    ) -> Outcome {
        let Ok(index) = self.load(instance.subject, [0x73; 32], Some(instance), ELF) else {
            return Outcome::Exit(EINVAL);
        };
        self.invoke(
            shell,
            index,
            17,
            argument,
            ptr::null_mut(),
            Some(instance),
            None,
            None,
        )
    }
    /// Test-only invocation of the same EL0 entry and syscall handler, with a
    /// real registry instance and a supervisor-owned, disposable Runtime.
    #[cfg(feature = "el0-selftest")]
    pub(crate) fn run_telephony_probe(
        &mut self,
        shell: &mut Shell,
        runtime: &mut gen_runtime::Runtime<platform::Block>,
        instance: AppInstanceId,
        mode: u64,
        argument: u64,
    ) -> Outcome {
        let Ok(index) = self.load(instance.subject, [0x74; 32], Some(instance), ELF) else {
            return Outcome::Exit(EINVAL);
        };
        self.invoke(
            shell,
            index,
            mode,
            argument,
            runtime,
            Some(instance),
            None,
            None,
        )
    }
    pub fn run_native(
        &mut self,
        shell: &mut Shell,
        runtime: &mut gen_runtime::Runtime<platform::Block>,
        instance: AppInstanceId,
        event: AppEvent,
    ) -> Result<(Outcome, ImageSource), gen_app_contract::AppError> {
        if matches!(event, AppEvent::Invoke(_)) {
            return Err(gen_app_contract::AppError::Denied);
        }
        let (index, source) = self.load_native(shell, runtime, instance)?;
        Ok((
            self.invoke(
                shell,
                index,
                0,
                0,
                runtime,
                Some(instance),
                Some(event),
                None,
            ),
            source,
        ))
    }
    fn load_native(
        &mut self,
        shell: &mut Shell,
        runtime: &mut gen_runtime::Runtime<platform::Block>,
        instance: AppInstanceId,
    ) -> Result<(usize, ImageSource), gen_app_contract::AppError> {
        let cached = self.residents.iter().position(|r| {
            r.as_ref()
                .is_some_and(|r| r.caller == instance.subject && r.verified.is_some())
        });
        let reused = if let Some(index) = cached {
            let receipt = self.residents[index]
                .as_ref()
                .and_then(|r| r.verified.as_ref())
                .expect("verified resident");
            runtime.resident_is_current(shell.applications(), instance, receipt)?
        } else {
            false
        };
        let (index, source) = if reused {
            let index = cached.expect("checked resident");
            self.clock = self.clock.saturating_add(1);
            self.residents[index].as_mut().expect("resident").used = self.clock;
            (index, ImageSource::Resident)
        } else {
            let (receipt, elf, vectors) =
                runtime.load_image_for_execution(shell.applications(), instance)?;
            let artifact = shell.applications().validate_instance(instance)?.artifact;
            self.evict(instance.subject);
            let index = self
                .load(instance.subject, artifact, Some(instance), &elf)
                .map_err(|_| gen_app_contract::AppError::Invalid)?;
            self.residents[index]
                .as_mut()
                .expect("loaded image")
                .verified = Some(receipt);
            self.residents[index]
                .as_mut()
                .expect("loaded image")
                .vectors = Some(vectors);
            (index, ImageSource::Verified)
        };
        Ok((index, source))
    }
    pub fn vectors(&self, caller: App) -> Option<gen_app_contract::vector::Assets> {
        self.residents
            .iter()
            .flatten()
            .find(|r| r.caller == caller)
            .and_then(|r| r.vectors.clone())
    }
    pub fn has_action_review(&self) -> bool {
        self.action_review.is_some()
    }
    pub fn take_action_review(&mut self) -> Option<gen_app_contract::actions::ReviewView> {
        self.action_review.take()
    }
    pub fn run_action(
        &mut self,
        shell: &mut Shell,
        runtime: &mut gen_runtime::Runtime<platform::Block>,
        execution: gen_runtime::actions::Execution,
    ) -> gen_app_contract::actions::Completion {
        use gen_app_contract::actions::Failure;
        let instance = execution.instance();
        let ready = runtime
            .validate_action_execution(shell.applications(), &execution, timer::seconds())
            .and_then(|()| self.load_native(shell, runtime, instance));
        let Ok((index, _)) = ready else {
            return runtime.finish_action_execution(
                shell.trusted_applications_mut(),
                execution,
                Err(Failure::Denied),
                timer::seconds(),
            );
        };
        let invocation = execution.invocation();
        self.invoke(
            shell,
            index,
            0,
            0,
            runtime,
            Some(instance),
            Some(AppEvent::Invoke(invocation)),
            Some(execution),
        );
        let (execution, value) = self
            .action_completion
            .take()
            .expect("action completion owns execution");
        let result = runtime.finish_action_execution(
            shell.trusted_applications_mut(),
            execution,
            value,
            timer::seconds(),
        );
        if shell.applications().validate_instance(instance).is_err() {
            self.evict(instance.subject);
        }
        result
    }
    pub fn take_scene(&mut self) -> Option<AppScene> {
        self.scene.take()
    }
    pub fn take_scene_set(&mut self) -> Option<gen_app_contract::scene::segmented::SceneSet> {
        self.scene_set.take()
    }
    pub fn run_builtin(
        &mut self,
        shell: &mut Shell,
        runtime: Option<&mut gen_runtime::Runtime<platform::Block>>,
        instance: AppInstanceId,
        event: AppEvent,
    ) -> Outcome {
        let Ok(record) = shell.applications().validate_instance(instance) else {
            return Outcome::Exit(EACCES);
        };
        if !record.builtin || record.id.subject() != Some(instance.subject) {
            return Outcome::Exit(EACCES);
        }
        // A separate cache identity prevents reuse of a developer-probe image.
        let Ok(index) = self.load(instance.subject, [0xb1; 32], Some(instance), BUILTIN_ELF) else {
            return Outcome::Exit(EINVAL);
        };
        self.invoke(
            shell,
            index,
            instance.subject.index() as u64,
            0,
            runtime.map_or(ptr::null_mut(), |r| r as *mut _),
            Some(instance),
            Some(event),
            None,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn invoke(
        &mut self,
        shell: &mut Shell,
        index: usize,
        mode: u64,
        argument: u64,
        runtime: *mut gen_runtime::Runtime<platform::Block>,
        instance: Option<AppInstanceId>,
        event: Option<AppEvent>,
        execution: Option<gen_runtime::actions::Execution>,
    ) -> Outcome {
        assert!(
            ACTIVE.load(Ordering::Acquire).is_null(),
            "nested EL0 invocation"
        );
        let invocation_epoch = crate::service::epoch();
        if !crate::service::operation_current() {
            self.action_completion =
                execution.map(|e| (e, Err(gen_app_contract::actions::Failure::Stale)));
            return Outcome::Timeout;
        }
        let resident = self.residents[index].as_ref().expect("loaded image");
        // Heap preparation belongs to Background before enter_user. SVC 32..35
        // only move/copy bounded, already allocated chunks.
        let segments = instance.and_then(|instance| {
            shell
                .applications()
                .validate_instance(instance)
                .ok()
                .filter(|record| {
                    record.manifest.abi >= gen_app_contract::PROJECT_ABI_VERSION
                        && execution.is_none()
                })
                .map(|record| {
                    gen_app_contract::scene::segmented::Assembler::new(
                        gen_app_contract::scene::segmented::Owner {
                            application: record.id,
                            instance: instance.generation,
                            epoch: invocation_epoch,
                        },
                    )
                })
        });
        let mut context = Context {
            caller: resident.caller,
            shell,
            image: &resident.image,
            epoch: invocation_epoch,
            deadline: crate::scheduler::execution_ticks().saturating_add(timer::frequency() / 10),
            outcome: Outcome::Timeout,
            runtime,
            volatile: &mut self.volatile,
            instance,
            event,
            viewport: instance.and_then(|instance| self.presentations.viewport(instance)),
            scroll_offset: instance
                .map_or(0, |instance| self.presentations.scroll_offset(instance)),
            scene: None,
            scene_set: None,
            segments,
            operations: 0,
            execution,
            completion: None,
            review: None,
        };
        // SAFETY: synchronous exclusive task invocation; ACTIVE is cleared before
        // returning. Exception handlers cannot retain any pointer into this frame.
        unsafe {
            let backing = (&raw mut BACKING).cast::<Backing>().add(index);
            let image = ptr::addr_of_mut!((*backing).image).cast::<u8>();
            let stack = ptr::addr_of_mut!((*backing).stack).cast::<u8>();
            ptr::write_bytes(stack, 0, STACK_SIZE);
            memory::activate_user(&resident.image, image as usize, stack as usize);
            if context.epoch != crate::service::epoch() {
                memory::deactivate_user();
                self.action_completion = context
                    .execution
                    .take()
                    .map(|e| (e, Err(gen_app_contract::actions::Failure::Stale)));
                return Outcome::Timeout;
            }
            ACTIVE.store(&mut context, Ordering::Release);
            enter_user(resident.image.entry, STACK_TOP, mode, argument);
            ACTIVE.store(ptr::null_mut(), Ordering::Release);
            memory::deactivate_user();
        }
        self.scene = if context.outcome == Outcome::Exit(0) {
            context.scene.take()
        } else {
            None
        };
        self.scene_set = if context.outcome == Outcome::Exit(0) {
            context.scene_set.take()
        } else {
            None
        };
        if context.outcome == Outcome::Timeout {
            let ticks = crate::scheduler::execution_ticks();
            let _ = writeln!(
                crate::console::Console,
                "EL0_ABORT expired={} revoked={} lateness_us={} calls={}",
                ticks >= context.deadline,
                context.epoch != crate::service::epoch(),
                timer::ticks_to_microseconds(ticks.saturating_sub(context.deadline)),
                context.operations
            );
        }
        self.action_completion = context.execution.take().map(|e| {
            (
                e,
                if context.outcome == Outcome::Exit(0) {
                    context
                        .completion
                        .take()
                        .unwrap_or(Err(gen_app_contract::actions::Failure::Indeterminate))
                } else {
                    Err(gen_app_contract::actions::Failure::Indeterminate)
                },
            )
        });
        if let Some(review) = context.review.take() {
            if context.outcome == Outcome::Exit(0) {
                self.action_review = Some(review);
            } else if !context.runtime.is_null() {
                unsafe {
                    (&mut *context.runtime).cancel_action(review.id);
                }
            }
        }
        if let Some(mut event) = context.event.take() {
            event.clear();
        }
        context.outcome
    }
    #[cfg(feature = "el0-selftest")]
    pub fn physical_image(&self, caller: App) -> u64 {
        let index = self
            .residents
            .iter()
            .position(|r| r.as_ref().is_some_and(|r| r.caller == caller))
            .expect("resident app");
        unsafe { (&raw const BACKING).cast::<Backing>().add(index) as u64 }
    }
}

fn errno(error: ServiceError) -> i64 {
    match error {
        ServiceError::Denied(_) => EACCES,
        ServiceError::InboxFull => EBUSY,
        _ => EINVAL,
    }
}

fn telephony_errno(error: gen_app_contract::AppError) -> i64 {
    use gen_app_contract::AppError;
    match error {
        AppError::Busy | AppError::Capacity => EBUSY,
        AppError::Invalid => EINVAL,
        AppError::Unsupported => ENODEV,
        AppError::Storage => EIO,
        AppError::StaleInstance => ESTALE,
        _ => EACCES,
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        if let Some(event) = &mut self.event {
            event.clear();
        }
        if let Some(scene) = &mut self.scene {
            scene.clear();
        }
        if let Some(Ok(Some(value))) = &mut self.completion {
            value.clear();
        }
    }
}
impl Context {
    fn syscall(&mut self, frame: &Frame) -> i64 {
        let [a, b, ..] = frame.registers;
        // SAFETY: ACTIVE points into the suspended run() frame. The exception
        // masks IRQ, so these borrows cannot overlap another service invocation.
        let shell = unsafe { &mut *self.shell };
        let image = unsafe { &*self.image };
        let now = timer::seconds();
        self.operations = self.operations.saturating_add(1);
        if self.operations > 32 {
            return EBUSY;
        }
        if let Some(execution) = self.execution.as_ref() {
            if self.runtime.is_null()
                || unsafe { &*self.runtime }
                    .validate_action_execution(shell.applications(), execution, now)
                    .is_err()
            {
                return EACCES;
            }
            let required = match frame.registers[8] {
                RESOURCE => Resource::ALL.get(a as usize).copied(),
                FIELD_PUBLISH | WIDGET_PUBLISH | SHARE_NOTE | INBOX_READ => {
                    Some(Resource::DataShare)
                }
                NOTE_READ => Some(Resource::FilesRead),
                NOTE_WRITE => Some(Resource::FilesWrite),
                SCENE_PUBLISH
                | SCENE_BEGIN
                | SCENE_SEGMENT
                | SCENE_COMMIT
                | SCENE_ABORT
                | ACTION_PROPOSE
                | ACTION_DISCOVER
                | ACTION_CANCEL
                | TELEPHONY_SUBMIT
                | TELEPHONY_PENDING
                | TELEPHONY_INTENT
                | TELEPHONY_SUBMIT_INTENT
                | TELEPHONY_INTENT_STATUS
                | TELEPHONY_CANCEL_INTENT
                | NOTIFICATION_COMMAND
                | SHARED_READ => return EACCES,
                _ => None,
            };
            if required.is_some_and(|r| !execution.permits(r)) {
                return EACCES;
            }
        }
        if matches!(
            frame.registers[8],
            SCENE_BEGIN | SCENE_SEGMENT | SCENE_COMMIT | SCENE_ABORT
        ) {
            return self.segmented_syscall(
                frame.registers[8],
                a,
                b,
                frame.registers[2],
                shell,
                image,
            );
        }
        match frame.registers[8] {
            SCROLL_OFFSET => i64::from(self.scroll_offset),
            VIEWPORT_METRICS => {
                let Some(viewport) = self.viewport else {
                    return 0;
                };
                let mut bytes = [0u8; EVENT_BYTES];
                let Ok(n) = AppEvent::ViewportChanged(viewport).encode(&mut bytes) else {
                    return EINVAL;
                };
                if b < n as u64 || !image.permits(a as usize, n, true) {
                    return EFAULT;
                }
                // SAFETY: validated writable user pages; public numeric data.
                unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), a as *mut u8, n) };
                n as i64
            }
            NOTIFICATION_COMMAND => {
                use gen_app_contract::notifications::application::{Command, WIRE_BYTES};
                if self.runtime.is_null() {
                    return ENOSYS;
                }
                let Some(instance) = self.instance else {
                    return EACCES;
                };
                if !(9..=WIRE_BYTES as u64).contains(&b)
                    || !image.permits(a as usize, b as usize, false)
                {
                    return EFAULT;
                }
                let mut wire = zeroize::Zeroizing::new([0; WIRE_BYTES]);
                // SAFETY: all source pages and the exact destination bound were
                // checked above. IRQ excludes the suspended runtime owner.
                unsafe {
                    core::ptr::copy_nonoverlapping(a as *const u8, wire.as_mut_ptr(), b as usize);
                }
                let command = match Command::decode(&wire[..b as usize]) {
                    Ok(command) => command,
                    Err(_) => return EINVAL,
                };
                // SAFETY: admission only copies bounded memory; no I/O/crypto.
                match unsafe { &mut *self.runtime }.submit_notification(
                    shell.trusted_applications_mut(),
                    instance,
                    command,
                    now,
                ) {
                    Ok(id) => id as i64,
                    Err(error) => telephony_errno(error),
                }
            }
            TELEPHONY_INTENT => {
                use gen_app_contract::telephony_request::INTENT_BYTES;
                if self.runtime.is_null() {
                    return ENOSYS;
                }
                let Some(instance) = self.instance else {
                    return EACCES;
                };
                // Validate the destination before consuming a prepared token.
                if b != INTENT_BYTES as u64 || !image.permits(a as usize, INTENT_BYTES, true) {
                    return EFAULT;
                }
                // SAFETY: the supervisor owner is suspended during this SVC;
                // token consumption is bounded and performs no I/O or crypto.
                match unsafe { &mut *self.runtime }.next_telephony_intent(
                    shell.applications(),
                    instance,
                    now,
                ) {
                    Ok(intent) => {
                        let bytes = intent.to_bytes();
                        // SAFETY: full destination range validated above.
                        unsafe {
                            ptr::copy_nonoverlapping(bytes.as_ptr(), a as *mut u8, INTENT_BYTES);
                        }
                        INTENT_BYTES as i64
                    }
                    Err(error) => telephony_errno(error),
                }
            }
            TELEPHONY_SUBMIT_INTENT => {
                use gen_app_contract::telephony_request::{Envelope, WIRE_BYTES};
                if self.runtime.is_null() {
                    return ENOSYS;
                }
                let Some(instance) = self.instance else {
                    return EACCES;
                };
                if b == 0 || b > WIRE_BYTES as u64 || !image.permits(a as usize, b as usize, false)
                {
                    return EFAULT;
                }
                let mut bytes = zeroize::Zeroizing::new([0; WIRE_BYTES]);
                // SAFETY: complete source range is readable and cannot be
                // remapped by EL0 while this synchronous copy executes.
                unsafe {
                    ptr::copy_nonoverlapping(a as *const u8, bytes.as_mut_ptr(), b as usize);
                }
                let Ok(envelope) = Envelope::decode(&bytes[..b as usize]) else {
                    return EINVAL;
                };
                // SAFETY: exclusive supervisor access; admission only queues.
                match unsafe { &mut *self.runtime }.submit_telephony_intent(
                    shell.trusted_applications_mut(),
                    instance,
                    envelope.intent,
                    envelope.request,
                    now,
                ) {
                    Ok(id) => i64::try_from(id).unwrap_or(EINVAL),
                    Err(error) => telephony_errno(error),
                }
            }
            TELEPHONY_INTENT_STATUS => {
                use gen_app_contract::telephony_request::{INTENT_BYTES, IntentId, STATUS_BYTES};
                if self.runtime.is_null() {
                    return ENOSYS;
                }
                let Some(instance) = self.instance else {
                    return EACCES;
                };
                if frame.registers[2] != STATUS_BYTES as u64
                    || !image.permits(a as usize, INTENT_BYTES, false)
                    || !image.permits(b as usize, STATUS_BYTES, true)
                {
                    return EFAULT;
                }
                let mut id = [0; INTENT_BYTES];
                // SAFETY: complete input validated; copied before any output
                // so overlapping EL0 source/destination cannot alias borrows.
                unsafe {
                    ptr::copy_nonoverlapping(a as *const u8, id.as_mut_ptr(), INTENT_BYTES);
                }
                let Ok(intent) = IntentId::from_bytes(id) else {
                    return EINVAL;
                };
                // SAFETY: suspended exclusive supervisor; prepared cache only.
                match unsafe { &mut *self.runtime }.telephony_intent_status(
                    shell.applications(),
                    instance,
                    intent,
                    now,
                ) {
                    Ok(None) => 0,
                    Ok(Some(status)) => {
                        let mut bytes = [0; STATUS_BYTES];
                        let Ok(n) = status.encode(&mut bytes) else {
                            return EINVAL;
                        };
                        // SAFETY: complete destination validated above.
                        unsafe {
                            ptr::copy_nonoverlapping(bytes.as_ptr(), b as *mut u8, n);
                        }
                        n as i64
                    }
                    Err(error) => telephony_errno(error),
                }
            }
            TELEPHONY_CANCEL_INTENT => {
                use gen_app_contract::telephony_request::{INTENT_BYTES, IntentId};
                if self.runtime.is_null() {
                    return ENOSYS;
                }
                let Some(instance) = self.instance else {
                    return EACCES;
                };
                if b != INTENT_BYTES as u64 || !image.permits(a as usize, INTENT_BYTES, false) {
                    return EFAULT;
                }
                let mut bytes = [0; INTENT_BYTES];
                // SAFETY: the entire EL0 source was validated before copying.
                unsafe {
                    ptr::copy_nonoverlapping(a as *const u8, bytes.as_mut_ptr(), INTENT_BYTES);
                }
                let Ok(intent) = IntentId::from_bytes(bytes) else {
                    return EINVAL;
                };
                // SAFETY: exclusive suspended supervisor, memory-only release;
                // this never cancels an operation already handed to the modem.
                match unsafe { &mut *self.runtime }.cancel_telephony_intent(
                    shell.applications(),
                    instance,
                    intent,
                    now,
                ) {
                    Ok(()) => 0,
                    Err(error) => telephony_errno(error),
                }
            }
            TELEPHONY_SUBMIT | TELEPHONY_PENDING => {
                if self.runtime.is_null() {
                    return ENOSYS;
                }
                let Some(instance) = self.instance else {
                    return EACCES;
                };
                if b == 0
                    || b > gen_app_contract::telephony_request::WIRE_BYTES as u64
                    || !image.permits(a as usize, b as usize, false)
                {
                    return EFAULT;
                }
                let mut bytes =
                    zeroize::Zeroizing::new([0; gen_app_contract::telephony_request::WIRE_BYTES]);
                // SAFETY: the complete EL0 source was checked readable above;
                // exception context cannot remap it during this bounded copy.
                unsafe {
                    ptr::copy_nonoverlapping(a as *const u8, bytes.as_mut_ptr(), b as usize);
                }
                let Ok(request) =
                    gen_app_contract::telephony_request::Request::decode(&bytes[..b as usize])
                else {
                    return EINVAL;
                };
                // SAFETY: runtime is the exclusive supervisor owner suspended
                // by this context. Submission only validates and queues data.
                if frame.registers[8] == TELEPHONY_PENDING {
                    return match unsafe { &mut *self.runtime }.telephony_pending_request(
                        shell.applications(),
                        instance,
                        &request,
                        now,
                    ) {
                        Ok(value) => i64::from(value),
                        Err(gen_app_contract::AppError::Busy) => EBUSY,
                        Err(gen_app_contract::AppError::Invalid) => EINVAL,
                        Err(_) => EACCES,
                    };
                }
                match unsafe { &mut *self.runtime }.submit_telephony_request(
                    shell.trusted_applications_mut(),
                    instance,
                    request,
                    now,
                ) {
                    Ok(id) => i64::try_from(id).unwrap_or(EINVAL),
                    Err(
                        gen_app_contract::AppError::Busy | gen_app_contract::AppError::Capacity,
                    ) => EBUSY,
                    Err(gen_app_contract::AppError::Invalid) => EINVAL,
                    Err(_) => EACCES,
                }
            }
            ACTION_DISCOVER => {
                if self.runtime.is_null() {
                    return ENOSYS;
                }
                let Some(instance) = self.instance else {
                    return EACCES;
                };
                let descriptor = unsafe { &*self.runtime }.action_descriptor(
                    shell.applications(),
                    instance,
                    frame.registers[2] as usize,
                    now,
                );
                match descriptor {
                    Ok(None) => 0,
                    Ok(Some(d)) => {
                        let mut bytes = [0; gen_app_contract::actions::DESCRIPTOR_BYTES];
                        let Ok(n) = d.encode(&mut bytes) else {
                            return EINVAL;
                        };
                        if b < n as u64 || !image.permits(a as usize, n, true) {
                            return EFAULT;
                        }
                        unsafe {
                            ptr::copy_nonoverlapping(bytes.as_ptr(), a as *mut u8, n);
                        }
                        n as i64
                    }
                    Err(_) => EACCES,
                }
            }
            ACTION_PROPOSE => {
                if self.runtime.is_null() {
                    return ENOSYS;
                }
                let Some(instance) = self.instance else {
                    return EACCES;
                };
                if b == 0
                    || b > gen_app_contract::actions::REQUEST_BYTES as u64
                    || !image.permits(a as usize, b as usize, false)
                {
                    return EFAULT;
                }
                let mut bytes =
                    zeroize::Zeroizing::new([0; gen_app_contract::actions::REQUEST_BYTES]);
                unsafe {
                    ptr::copy_nonoverlapping(a as *const u8, bytes.as_mut_ptr(), b as usize);
                }
                let Ok(mut request) =
                    gen_app_contract::actions::Request::decode(&bytes[..b as usize])
                else {
                    return EINVAL;
                };
                let result = unsafe { &mut *self.runtime }.propose_action(
                    shell.applications(),
                    instance,
                    request,
                    now,
                );
                request.invocation.clear();
                match result {
                    Ok(review) => {
                        let id = review.id;
                        self.review = Some(review);
                        i64::from(id)
                    }
                    Err(gen_app_contract::AppError::Busy) => EBUSY,
                    Err(_) => EACCES,
                }
            }
            ACTION_CANCEL => {
                if self.runtime.is_null() {
                    return ENOSYS;
                }
                let Some(instance) = self.instance else {
                    return EACCES;
                };
                let Ok(request) = u32::try_from(a) else {
                    return EINVAL;
                };
                if unsafe { &mut *self.runtime }.cancel_owned_action(instance, request) {
                    0
                } else {
                    EACCES
                }
            }
            ACTION_COMPLETE => {
                if self.execution.is_none() || self.completion.is_some() {
                    return EACCES;
                }
                if b == 0
                    || b > gen_app_contract::actions::COMPLETION_BYTES as u64
                    || !image.permits(a as usize, b as usize, false)
                {
                    return EFAULT;
                }
                let mut bytes =
                    zeroize::Zeroizing::new([0; gen_app_contract::actions::COMPLETION_BYTES]);
                unsafe {
                    ptr::copy_nonoverlapping(a as *const u8, bytes.as_mut_ptr(), b as usize);
                }
                match gen_app_contract::actions::Completion::decode(&bytes[..b as usize]) {
                    Ok(mut value) if value.request == 0 => {
                        self.completion = Some(value.result);
                        value.clear();
                        0
                    }
                    _ => EINVAL,
                }
            }

            FIELD_PUBLISH => {
                let Some(instance) = self.instance else {
                    return EACCES;
                };
                if !(8..=88).contains(&b) || !image.permits(a as usize, b as usize, false) {
                    return EFAULT;
                }
                let mut bytes = zeroize::Zeroizing::new([0; 88]);
                unsafe {
                    ptr::copy_nonoverlapping(a as *const u8, bytes.as_mut_ptr(), b as usize);
                }
                shell
                    .publish_native(instance, &bytes[..b as usize], now)
                    .map_or(EACCES, |_| 0)
            }
            SCENE_PUBLISH => {
                if self.scene_set.is_some() || self.segments.as_ref().is_some_and(|s| s.active()) {
                    return EINVAL;
                }
                if self.instance.is_none() || b == 0 || b > SCENE_BYTES as u64 {
                    return EINVAL;
                }
                if !image.permits(a as usize, b as usize, false) {
                    return EFAULT;
                }
                let mut buffer = zeroize::Zeroizing::new([0; SCENE_BYTES]);
                unsafe {
                    ptr::copy_nonoverlapping(a as *const u8, buffer.as_mut_ptr(), b as usize);
                }
                match AppScene::decode(&buffer[..b as usize]) {
                    Ok(mut scene) => {
                        if let Err(error) = self.validate_scene(shell, &scene) {
                            scene.clear();
                            return error;
                        }
                        if let Some(old) = &mut self.scene {
                            old.clear();
                        }
                        self.scene = Some(scene);
                        0
                    }
                    Err(_) => EINVAL,
                }
            }
            EVENT_READ => {
                let Some(event) = self.event.as_ref() else {
                    return 0;
                };
                let mut buffer = zeroize::Zeroizing::new([0; EVENT_BYTES]);
                match event.encode(&mut buffer[..]) {
                    Ok(n) => {
                        if b < n as u64 || !image.permits(a as usize, n, true) {
                            return EFAULT;
                        }
                        if let Some(mut event) = self.event.take() {
                            event.clear();
                        }
                        unsafe {
                            ptr::copy_nonoverlapping(buffer.as_ptr(), a as *mut u8, n);
                        }
                        n as i64
                    }
                    Err(_) => EINVAL,
                }
            }
            PRIVATE_READ | PRIVATE_WRITE | SHARED_READ => {
                let Some(instance) = self.instance else {
                    return EACCES;
                };
                if b == 0 || b > gen_runtime::PRIVATE_BYTES as u64 {
                    return EINVAL;
                }
                let read = frame.registers[8] != PRIVATE_WRITE;
                if !image.permits(a as usize, b as usize, read) {
                    return EFAULT;
                }
                let Ok(slot) = u32::try_from(frame.registers[2]) else {
                    return EINVAL;
                };
                let started = crate::scheduler::execution_ticks();
                let result = if read {
                    let clear = if frame.registers[8] == SHARED_READ {
                        if self.runtime.is_null() || slot != 0 {
                            return EACCES;
                        }
                        // Same supervisor-owned invocation and checked user buffer as PRIVATE_READ.
                        unsafe { &mut *self.runtime }.read_shared_document(
                            shell.trusted_applications_mut(),
                            instance,
                            b as usize,
                            now,
                        )
                    } else if self.runtime.is_null() {
                        unsafe { &mut *self.volatile }.read_private(
                            shell.applications(),
                            instance,
                            slot,
                        )
                    } else {
                        unsafe { &mut *self.runtime }.read_private(
                            shell.applications(),
                            instance,
                            slot,
                        )
                    };
                    match clear {
                        Ok(clear) => {
                            if clear.len() > b as usize {
                                EINVAL
                            } else {
                                unsafe {
                                    ptr::copy_nonoverlapping(
                                        clear.as_ptr(),
                                        a as *mut u8,
                                        clear.len(),
                                    );
                                }
                                clear.len() as i64
                            }
                        }
                        Err(gen_app_contract::AppError::NotFound) => ENOENT,
                        Err(
                            gen_app_contract::AppError::Storage
                            | gen_app_contract::AppError::Authentication,
                        ) => EIO,
                        Err(_) => EACCES,
                    }
                } else {
                    let mut buffer = zeroize::Zeroizing::new([0; gen_runtime::PRIVATE_BYTES]);
                    unsafe {
                        ptr::copy_nonoverlapping(a as *const u8, buffer.as_mut_ptr(), b as usize);
                    }
                    let bytes = &buffer[..b as usize];
                    if self.runtime.is_null() {
                        unsafe { &mut *self.volatile }.write_private(
                            shell.applications(),
                            instance,
                            slot,
                            bytes,
                        )
                    } else {
                        unsafe { &mut *self.runtime }.write_private(
                            shell.applications(),
                            instance,
                            slot,
                            bytes,
                        )
                    }
                    .map_or(EACCES, |_| 0)
                };
                self.deadline = self
                    .deadline
                    .saturating_add(crate::scheduler::execution_ticks().saturating_sub(started));
                result
            }
            SYSTEM_CONTEXT | SYSTEM_CONTEXT_V2 => {
                use gen_app_contract::system::{CONTEXT_BYTES, SystemContext};
                if b != CONTEXT_BYTES as u64 || !image.permits(a as usize, CONTEXT_BYTES, true) {
                    return EFAULT;
                }
                if shell.policy().locked() {
                    return EACCES;
                }
                let context = if self.runtime.is_null() {
                    SystemContext::default()
                } else {
                    let runtime = unsafe { &*self.runtime };
                    let settings = runtime.system_settings();
                    SystemContext {
                        language: settings.language,
                        keyboard: settings.keyboard,
                        account: matches!(
                            runtime.session(),
                            gen_system::account::Session::Account(_)
                        ),
                        persistent_data: runtime
                            .feature(gen_system::account::Feature::PersistentData),
                        hour_24: settings.hour_24,
                        utc_offset: <platform::Active as gen_hal::Platform>::status()
                            .utc_seconds
                            .and_then(|s| settings.timezone.offset(s))
                            .unwrap_or(0),
                        timezone: gen_app_contract::Text::new(settings.timezone.name())
                            .unwrap_or_default(),
                    }
                };
                let bytes = if frame.registers[8] == SYSTEM_CONTEXT_V2 {
                    context.encode_v2()
                } else {
                    context.encode()
                };
                unsafe {
                    ptr::copy_nonoverlapping(bytes.as_ptr(), a as *mut u8, bytes.len());
                }
                CONTEXT_BYTES as i64
            }
            UPTIME => now as i64,
            RESOURCE => {
                let Some(resource) = Resource::ALL.get(a as usize) else {
                    return EINVAL;
                };
                match shell.access_for(self.caller, *resource, now) {
                    Ok(()) => ENODEV,
                    Err(_) => EACCES,
                }
            }
            NOTE_WRITE | NOTE_READ | INBOX_READ | WIDGET_PUBLISH => {
                let write_to_user = !matches!(frame.registers[8], NOTE_WRITE | WIDGET_PUBLISH);
                if b == 0 || b > NOTE_CAPACITY as u64 {
                    return EINVAL;
                }
                if !image.permits(a as usize, b as usize, write_to_user) {
                    return EFAULT;
                }
                let mut buffer = [0u8; NOTE_CAPACITY];
                if !write_to_user {
                    // SAFETY: every source page was checked and mappings cannot
                    // change in this non-nested exception. No user pointer escapes.
                    unsafe {
                        ptr::copy_nonoverlapping(a as *const u8, buffer.as_mut_ptr(), b as usize);
                    }
                    if frame.registers[8] == WIDGET_PUBLISH {
                        return match shell.publish_widget(self.caller, &buffer[..b as usize], now) {
                            Ok(()) => 0,
                            Err(gen_desktop::data::DataError::Invalid) => EINVAL,
                            Err(_) => EACCES,
                        };
                    }
                    let Ok(text) = core::str::from_utf8(&buffer[..b as usize]) else {
                        return EINVAL;
                    };
                    return shell
                        .write_note(self.caller, text, now)
                        .map_or_else(errno, |()| 0);
                }
                let result = if frame.registers[8] == NOTE_READ {
                    shell.read_note(self.caller, &mut buffer[..b as usize], now)
                } else {
                    shell
                        .read_inbox(self.caller, &mut buffer[..b as usize], now)
                        .map(|m| m.map_or(0, |(_, len)| len))
                };
                match result {
                    Err(error) => errno(error),
                    Ok(len) => {
                        // SAFETY: destination was validated writable for at least
                        // len bytes. Services return initialized, bounded data only.
                        unsafe {
                            ptr::copy_nonoverlapping(buffer.as_ptr(), a as *mut u8, len);
                        }
                        len as i64
                    }
                }
            }
            SHARE_NOTE => {
                let Some(recipient) = App::ALL.get(a as usize) else {
                    return EINVAL;
                };
                shell
                    .send_note(self.caller, *recipient, now)
                    .map_or_else(errno, |()| 0)
            }
            _ => ENOSYS,
        }
    }
}

/// Returns true only to abandon a user frame; kernel interrupts always resume.
pub fn interrupt(status: u64) -> bool {
    if !crate::arch::cpu::user_status(status) {
        return false;
    }
    let active = ACTIVE.load(Ordering::Acquire);
    if active.is_null() {
        return false;
    }
    // SAFETY: exception entry masks IRQs and only CPU0 uses ACTIVE.
    let context = unsafe { &mut *active };
    if crate::scheduler::execution_ticks() >= context.deadline
        || context.epoch != crate::service::epoch()
    {
        context.outcome = Outcome::Timeout;
        true
    } else {
        false
    }
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn handle_user_exception(frame: &mut Frame) -> u64 {
    let active = ACTIVE.load(Ordering::Acquire);
    if active.is_null() || !crate::arch::cpu::user_status(frame.status) {
        crate::halt();
    }
    // SAFETY: lower-EL sync exception, single CPU, IRQ masked. The frame was
    // completely initialized by assembly on a trusted, 16-byte-aligned stack.
    let context = unsafe { &mut *active };
    let (syndrome, address) = crate::arch::cpu::exception_info(frame);
    if syndrome >> 26 != 0x15 {
        context.outcome = Outcome::Fault {
            syndrome,
            pc: frame.pc,
            address,
        };
        return 1;
    }
    if crate::scheduler::execution_ticks() >= context.deadline
        || context.epoch != crate::service::epoch()
    {
        context.outcome = Outcome::Timeout;
        return 1;
    }
    if frame.registers[8] == EXIT {
        context.outcome = Outcome::Exit(frame.registers[0] as i64);
        return 1;
    }
    // Service owns Context, Runtime and EL0 mappings. UI preemption touches
    // only its own immutable snapshot; no IRQ borrows this Context at EL1.
    crate::arch::enable_interrupts();
    frame.registers[0] = context.syscall(frame) as u64;
    let _ = crate::arch::disable_interrupts();
    if context.epoch != crate::service::epoch() {
        context.outcome = Outcome::Timeout;
        1
    } else {
        0
    }
}

fn parse_image(bytes: &[u8]) -> Result<Image, gen_abi::ElfError> {
    #[cfg(target_arch = "x86_64")]
    let isa = gen_abi::Architecture::X86_64;
    #[cfg(target_arch = "aarch64")]
    let isa = gen_abi::Architecture::Aarch64;
    Image::parse_for(bytes, isa)
}
