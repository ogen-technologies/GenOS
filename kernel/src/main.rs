#![no_std]
#![no_main]
extern crate alloc;

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
compile_error!("Select an admitted bare-metal BSP target");

mod applications;
mod arch;
mod charge_only;
mod console;
mod drivers;
mod entropy;
mod heap;
#[cfg(all(target_arch = "x86_64", feature = "native-inference"))]
mod inference;
mod interface;
mod platform;
mod power;
mod projects;
#[cfg(feature = "runtime-lab")]
mod runtime_lab;
mod scheduler;
mod service;
mod store;
#[cfg(feature = "release-qualification")]
mod supervision;
mod task;

use arch::cpu::{memory, timer};
use console::Console;
use core::{
    arch::{asm, global_asm},
    fmt::Write,
    panic::PanicInfo,
};
use gen_hal::{DisplayDevice, InputDevice, InterruptController, Platform};
use gen_shell::{LineBuffer, LineEvent, Shell};

#[cfg(target_arch = "aarch64")]
global_asm!(".equ OGEN_GIC_V3, {gic}", include_str!(env!("GEN_OS_ENTRY")),
            gic = const cfg!(feature = "gic-v3") as u32);
#[cfg(target_arch = "x86_64")]
global_asm!(".equ OGEN_INFERENCE, {inference}",include_str!(env!("GEN_OS_ENTRY")),inference=const cfg!(feature="native-inference") as u32,options(att_syntax));

#[unsafe(no_mangle)]
extern "C" fn kernel_main(firmware: usize) -> ! {
    // SAFETY: the entry preserves the firmware handoff; no driver or MMU has
    // touched hardware yet. A BSP validates ownership before console setup.
    if unsafe { platform::Active::prepare_boot(firmware) }.is_err() {
        platform::Active::fault(gen_hal::Fault::BootContract);
        halt();
    }
    // SAFETY: selected board contract, CPU0 alone, MMU disabled at entry.
    unsafe {
        Console::init();
    }
    let _ = writeln!(
        Console,
        "GEN OS 0.1 / NATIVE / DEVELOPMENT / {}",
        platform::Active::NAME
    );
    // SAFETY: entry.S sets EL1, clears BSS, and masks all interrupts on CPU0.
    unsafe {
        memory::init(platform::Active::MEMORY);
        if platform::Active::mapped_boot().is_err() {
            platform::Active::fault(gen_hal::Fault::MappedBootContract);
            halt();
        }
        heap::init(platform::Active::HEAP.expect("platform heap"));
    }
    let _ = writeln!(
        Console,
        "MMU: ON / TEXT: RX / DATA: RW,NX / STACK GUARD: ON"
    );
    protection_probe();
    #[cfg(target_arch = "x86_64")]
    if let Err(reason) = timer::early_init() {
        let _ = writeln!(Console, "CLOCK FAILED: {}", reason);
        halt();
    }
    #[cfg(all(target_arch = "x86_64", feature = "pc-nvme-selftest"))]
    platform::Active::nvme_selftest().expect("NVMe read-only reference");
    #[cfg(feature = "cpu-scaler-selftest")]
    arch::cpu::scaler::selftest::run();
    #[cfg(feature = "graphics-selftest")]
    platform::graphics_probe();
    // SAFETY: board reservations are mapped, one instance per physical device.
    let mut display = match unsafe { platform::Display::init() } {
        Ok(mut display) => {
            let surface = display.surface();
            let _ = writeln!(
                Console,
                "DISPLAY: {}x{} / XRGB8888",
                surface.width(),
                surface.height()
            );
            Some(display)
        }
        Err(reason) => {
            let _ = writeln!(Console, "DISPLAY unavailable: {reason} / startup stopped");
            halt()
        }
    };
    #[allow(unused_mut)] // The native inference diagnostic borrows this owner.
    let mut shell = Shell::new();
    let mut console_input = LineBuffer::new();
    // SAFETY: unique input device, MMIO and private DMA buffers mapped.
    let mut input_devices = match unsafe { platform::Input::init() } {
        Ok(devices) => {
            let _ = writeln!(Console, "INPUT: ready");
            Some(devices)
        }
        Err(reason) => {
            let _ = writeln!(Console, "INPUT unavailable: {reason}");
            None
        }
    };
    let (width, height) = display
        .as_mut()
        .map(|display| {
            let s = display.surface();
            (s.width(), s.height())
        })
        .unwrap_or((gen_ui::WIDTH, gen_ui::HEIGHT));
    if let Err(reason) = timer::init() {
        let _ = writeln!(Console, "INTERRUPT INIT FAILED: {reason}");
        halt();
    }
    #[cfg(feature = "device-deadline-selftest")]
    timer::selftest::run();
    if let Some(devices) = &mut input_devices {
        if let Err(reason) = devices.enable_interrupts::<platform::Interrupts>() {
            let _ = writeln!(Console, "INPUT IRQ INIT FAILED: {reason}");
            halt();
        }
        let _ = writeln!(Console, "INPUT: interrupt wakeups enabled");
        #[cfg(all(target_arch = "x86_64", feature = "pc-input-selftest"))]
        drivers::pc::input_probe::run(devices);
    }
    if platform::Active::boot_power_mode() == gen_system::power::charging::BootMode::ChargeOnly {
        if let Some(display) = &mut display {
            charge_only::run(display, &mut input_devices, false);
        }
        halt();
    }
    if let Some(display) = &mut display {
        display
            .enable_interrupts::<platform::Interrupts>()
            .expect("display IRQ");
    }
    // SAFETY: this sole UI instance owns all render cache/scratch references.
    let mut interface = unsafe { interface::Interface::new(width, height) };
    // Absence is fail-closed for cryptography; there is no timer-derived fallback.
    interface.system_projection(gen_system::setup::Projection::LOADING);
    if let Some(display) = &mut display {
        interface.refresh(display, &shell);
    }
    if unsafe { entropy::init() }.is_err() {
        let _ = writeln!(
            Console,
            "ENTROPY: unavailable / encrypted services disabled"
        );
    }
    #[cfg(all(target_arch = "x86_64", feature = "pc-network-selftest"))]
    drivers::pc::network_probe::run();
    let _ = writeln!(
        Console,
        "INTERRUPTS: {} / physical timer / 32 Hz idle, adaptive motion up to 120 Hz",
        platform::Interrupts::NAME
    );
    // SAFETY: single supervisor, no EL0 execution has started.
    #[allow(unused_mut)] // Dedicated EL0 selftest runs before service ownership.
    let mut tasks = match unsafe { task::Tasks::new() } {
        Ok(tasks) => tasks,
        Err(error) => {
            let _ = writeln!(Console, "USER IMAGE REJECTED: {error:?}");
            halt();
        }
    };
    #[cfg(all(target_arch = "x86_64", feature = "inference-selftest"))]
    inference::test(&mut tasks, &mut shell);
    let _ = writeln!(
        Console,
        "EL0: 4 private resident images / checked syscalls / 100 ms execution budget"
    );
    #[cfg(feature = "el0-selftest")]
    {
        tasks = task_tests::run(tasks, &mut interface);
    }
    if let Some(display) = &mut display {
        interface.refresh(display, &shell);
    }
    let _ = writeln!(Console, "BOOT_READY / locked / default deny / type help");
    let _ = write!(Console, "gen> ");
    let mut snapshot = service::Snapshot::new(&shell, 0);
    let service = service::Service::new(shell, None, tasks);
    let mut client = service::Client::new();
    // SAFETY: transfer sole service ownership to its guarded stack, once on CPU0.
    unsafe {
        scheduler::start(
            service::entry,
            alloc::boxed::Box::into_raw(service) as usize,
        );
    }
    // Bootstrap is service work even before the first input or queued command.
    scheduler::wake_service();
    let mut next_console = 0;
    #[cfg(feature = "runtime-lab")]
    let mut laboratory = platform::Active::runtime_qualification().then(runtime_lab::Run::new);
    #[cfg(feature = "runtime-lab")]
    let mut diagnostic_stopping = false;
    let mut pending_power: Option<(gen_system::power::Request, gen_hal::power::Handoff)> = None;
    loop {
        client.poll(&mut interface, &mut snapshot);
        #[cfg(feature = "runtime-lab")]
        {
            if !diagnostic_stopping
                && let Some(lab) = &mut laboratory
                && !lab.poll(&mut interface, snapshot.view())
            {
                diagnostic_stopping = true;
                let (power, frames, presentation) = interface.qualification_context();
                platform::Active::qualification_context(power, frames, presentation);
            }
            if diagnostic_stopping {
                if client.seal_diagnostic(&mut interface, &mut snapshot) {
                    if let Some(display) = &mut display {
                        platform::Active::finish_qualification(display, false);
                    }
                    halt();
                }
                // No new UI/input/power action can race the terminal service
                // acknowledgement. Device maintenance and the service owner
                // retain their normal bounded scheduler path until it arrives.
                platform::Active::progress();
                timer::schedule_device(platform::Active::next_maintenance_us());
                if !scheduler::run_service() {
                    scheduler::park_ui(None);
                }
                continue;
            }
        }
        client.security_barrier(&mut interface, &mut snapshot);
        scheduler::set_energy_saver(interface.energy_saver());
        if pending_power.is_none()
            && !platform::Active::maintenance_pending()
            && !interface.security_frame_pending(snapshot.view())
            && let Some(release) = scheduler::ordinary_ui_release()
        {
            // The security barrier above stays responsive even with no normal
            // CPU credit. Preserve real device deadlines; no busy-wait or frame
            // work is used to fill the rest of this 100 ms budget window.
            scheduler::park_ui(Some(release));
            continue;
        }
        if pending_power.is_none() {
            interface.poll_system_controls();
        }
        if let Some(devices) = &mut input_devices {
            // Consume the bounded input handoff before composing another frame.
            // Rendering after every 16 moves could postpone a queued release
            // for several software frames, even once DMA loss was prevented.
            for _ in 0..256 {
                let Some(event) = devices.poll_sample() else {
                    break;
                };
                // Consume releases/cancels without accepting another session
                // or UI action after durable power preparation has completed.
                if pending_power.is_some() {
                    continue;
                }
                // The extended release episode keeps the vault closed while
                // exercising the real storage/service/power owners.
                if platform::Active::qualification_extended() {
                    continue;
                }
                client.security_barrier(&mut interface, &mut snapshot);
                if let Some(app) = interface.input(event, snapshot.view()) {
                    client.launch(app, &mut interface);
                }
                if let Some(request) = interface.request() {
                    client.request(request, &mut interface, &mut snapshot);
                }
            }
        }
        if let Some(request) = interface.request() {
            client.request(request, &mut interface, &mut snapshot);
        }
        let console_now = timer::milliseconds();
        if pending_power.is_none()
            && !platform::Active::qualification_extended()
            && console_now >= next_console
        {
            next_console = console_now.saturating_add(31);
            for _ in 0..256 {
                let Some(byte) = Console::get() else {
                    break;
                };
                if byte == b'\r' || byte == b'\n' {
                    let _ = writeln!(Console);
                } else if byte.is_ascii_graphic() || byte == b' ' {
                    Console::put(byte);
                }
                match console_input.feed(byte) {
                    LineEvent::Ready(line) => {
                        if line.trim() == "ui capture" && !interface.terminal_private() {
                            if let Some(display) = &mut display {
                                let result = display.capture();
                                let _ = writeln!(
                                    Console,
                                    "CAPTURE: {result:?} / address={:x?}",
                                    display.capture_address()
                                );
                            }
                            let _ = write!(Console, "gen> ");
                        } else if interface.command(line) {
                            // Serial device simulation has the same immediate
                            // restrictive boundary as a physical button event.
                            if let Some(request) = interface.request() {
                                client.request(request, &mut interface, &mut snapshot);
                            }
                            let _ = write!(Console, "gen> ");
                        } else {
                            client.console(line);
                        }
                    }
                    LineEvent::Rejected => {
                        let _ = writeln!(Console, "ERROR: entire input line rejected\ngen> ");
                    }
                    LineEvent::Pending => {}
                }
            }
        }
        // Progress deadline-sensitive device owners before starting a possibly
        // long composition. Their IRQ only wakes us; it never performs I/O.
        platform::Active::progress();
        timer::schedule_device(platform::Active::next_maintenance_us());
        client.security_barrier(&mut interface, &mut snapshot);
        if let Some(display) = &mut display
            && pending_power.is_none()
        {
            if platform::Active::maintenance_pending() {
                interface.maintain(display, snapshot.view());
            } else {
                interface.refresh(display, snapshot.view());
            }
            timer::schedule_presentation(display.next_presentation_us());
        }
        // Graphics/device failures originate during refresh too. Restrict the
        // snapshot before yielding to service work or accepting more input.
        if let Some(request) = interface.request() {
            client.request(request, &mut interface, &mut snapshot);
        }
        if pending_power.is_none()
            && let Some(request) = interface.power_handoff()
        {
            pending_power = Some((request, gen_hal::power::Handoff::default()));
        }
        if let Some((request, handoff)) = &mut pending_power {
            use gen_hal::power::Preparation;
            let now = timer::microseconds();
            let before = handoff.phase();
            let state = handoff.poll(
                request.action,
                now,
                display.as_mut(),
                platform::Active::quiesce_power,
                platform::Active::prepare_power,
            );
            if handoff.phase() != before {
                platform::Active::qualification_power_phase(handoff.phase(), now);
            }
            match state {
                Preparation::Pending => {
                    timer::schedule_presentation(Some(now.saturating_add(1000)));
                }
                Preparation::Ready => {
                    let action = request.action;
                    pending_power = None;
                    let _ = writeln!(Console, "SYSTEM_POWER: prepared {:?}", action);
                    #[cfg(feature = "runtime-lab")]
                    if laboratory.is_some()
                        && !(action == gen_system::power::Action::Shutdown
                            && platform::Active::qualification_charge_only())
                        && let Some(display) = &mut display
                    {
                        platform::Active::finish_qualification(display, true);
                    }
                    let Err(why) = power::execute(action);
                    if action == gen_system::power::Action::Shutdown
                        && why == gen_system::power::Failure::ExternalPower
                        && platform::Active::charge_only_supported()
                        && let Some(display) = &mut display
                    {
                        charge_only::run(display, &mut input_devices, true);
                    }
                    platform::Active::cancel_power();
                    interface.power_hardware_failed(why, true);
                }
                Preparation::Failed => {
                    #[cfg(feature = "runtime-lab")]
                    if laboratory.is_some()
                        && let Some(display) = &mut display
                    {
                        platform::Active::qualification_failed(
                            ogen_device_lab_agent::runtime::Failure::DeviceRetirement as u8,
                            now,
                        );
                        platform::Active::finish_qualification(display, false);
                    }
                    pending_power = None;
                    platform::Active::cancel_power();
                    interface.power_hardware_failed(gen_system::power::Failure::Firmware, false);
                }
            }
        }
        if !scheduler::run_service() {
            scheduler::park_ui(None);
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn handle_irq_frame(frame: &mut task::Frame) -> usize {
    scheduler::interrupt(frame)
}

fn run_application(tasks: &mut task::Tasks, shell: &mut Shell, app: gen_policy::App) {
    let result = tasks.run(shell, app, 0, app.index() as u64);
    shell.execution_finished(match result {
        task::Outcome::Exit(code) => Some(code),
        _ => None,
    });
    shell.publish_execution(
        app,
        match result {
            task::Outcome::Exit(code) => Some(code),
            _ => None,
        },
        timer::seconds(),
    );
    let _ = writeln!(Console, "APP EL0 {}: {result:?}", app.name());
}

#[cfg(feature = "el0-selftest")]
mod task_tests;

#[unsafe(no_mangle)]
extern "C" fn fatal_exception(esr: u64, elr: u64, far: u64) -> ! {
    platform::Active::fault(gen_hal::Fault::Exception {
        syndrome: esr,
        pc: elr,
        address: far,
    });
    let _ = writeln!(
        Console,
        "FAULT esr={esr:#018x} elr={elr:#018x} far={far:#018x}"
    );
    halt()
}

#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    platform::Active::fault(info.location().map_or(
        gen_hal::Fault::Panic {
            source: 0,
            line: 0,
            column: 0,
        },
        |site| gen_hal::Fault::panic_at(site.file(), site.line(), site.column()),
    ));
    let _ = writeln!(Console, "KERNEL PANIC: {info}");
    halt()
}

fn halt() -> ! {
    let _ = arch::disable_interrupts();
    loop {
        #[cfg(target_arch = "aarch64")]
        unsafe {
            asm!("wfe", options(nostack, preserves_flags));
        }
        #[cfg(target_arch = "x86_64")]
        unsafe {
            asm!("hlt", options(nostack));
        }
    }
}

fn protection_probe() {
    #[cfg(feature = "probe-write-text")]
    {
        let _ = writeln!(Console, "PROBE: write-text");
        // SAFETY: intentionally faults in a dedicated test image only. A store
        // instruction avoids creating an invalid Rust mutable code reference.
        unsafe {
            #[cfg(target_arch = "aarch64")]
            asm!("str xzr, [{address}]", address = in(reg) kernel_main as *const () as usize, options(nostack));
            #[cfg(target_arch = "x86_64")]
            asm!("mov qword ptr [{address}], 0", address=in(reg)kernel_main as *const () as usize,options(nostack));
        }
    }
    #[cfg(feature = "probe-execute-data")]
    {
        let _ = writeln!(Console, "PROBE: execute-data");
        // SAFETY: reserved RAM is NX. The instruction abort must occur before
        // any uninitialized bytes are executed; this image is never distributed.
        unsafe {
            #[cfg(target_arch = "aarch64")]
            asm!("blr {address}", address = in(reg) platform::Active::MEMORY.dma.start, clobber_abi("C"));
            #[cfg(target_arch = "x86_64")]
            asm!("call {address}", address=in(reg)platform::Active::MEMORY.dma.start,clobber_abi("C"));
        }
    }
    #[cfg(feature = "probe-stack-guard")]
    {
        unsafe extern "C" {
            static __stack_guard: u8;
        }
        let _ = writeln!(Console, "PROBE: stack-guard");
        // SAFETY: deliberate read of an unmapped guard page, in a test image.
        unsafe {
            #[cfg(target_arch = "aarch64")]
            asm!("ldr xzr, [{address}]", address = in(reg) &raw const __stack_guard, options(nostack));
            #[cfg(target_arch = "x86_64")]
            asm!("mov rax, [{address}]",address=in(reg)&raw const __stack_guard,out("rax")_,options(nostack));
        }
    }
}
