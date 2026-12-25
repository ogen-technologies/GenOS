//! Executed only by the dedicated QEMU test build, using actual EL0 instructions.
use crate::{
    console::Console,
    task::{Outcome, Tasks},
    timer,
};
use core::fmt::{self, Write};
use gen_policy::App;
use gen_shell::Shell;
mod segmented;
mod telephony;

use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
static AUDIT_USER_IO: AtomicBool = AtomicBool::new(false);
static DEVICE_IO: AtomicU64 = AtomicU64::new(0);
/// All synchronous VirtIO submissions, including entropy, enter here in the
/// dedicated test build. Ordinary storage probes retain their existing rules.
pub(crate) fn device_io() {
    assert!(
        !AUDIT_USER_IO.load(Ordering::Acquire) || !crate::task::user_active(),
        "SVC21-24 performed device I/O"
    );
    DEVICE_IO.fetch_add(1, Ordering::Relaxed);
}

struct Discard;
impl Write for Discard {
    fn write_str(&mut self, _: &str) -> fmt::Result {
        Ok(())
    }
}
fn admin(shell: &mut Shell, command: &str) {
    shell
        .execute(command, timer::seconds(), &mut Discard)
        .unwrap();
}
fn passed(name: &str) {
    let _ = writeln!(Console, "EL0_TEST {name}: PASS");
}
/// Exercise the execution clock with real UI/service context switches, not only
/// the early-boot hardware-clock fallback exercised by `run`.
pub fn scheduled(tasks: &mut Tasks) {
    assert!(crate::scheduler::service_context());
    let mut shell = Shell::new();
    let start = crate::scheduler::execution_ticks();
    let switches = crate::scheduler::switches();
    assert_eq!(tasks.run(&mut shell, App::Atlas, 7, 0), Outcome::Timeout);
    let consumed = crate::scheduler::execution_ticks() - start;
    assert!(consumed >= timer::frequency() / 10 && consumed < timer::frequency());
    assert!(crate::scheduler::switches() > switches);
    // SAFETY: the probe returned; no EL0 invocation or user copy remains active.
    unsafe { tasks.reset() };
    passed("scheduled-infinite-loop-preempted");
}
fn exit(
    tasks: &mut Tasks,
    shell: &mut Shell,
    app: App,
    mode: u64,
    arg: u64,
    expected: i64,
    name: &str,
) {
    let outcome = tasks.run(shell, app, mode, arg);
    assert_eq!(outcome, Outcome::Exit(expected), "{name}");
    passed(name);
}
pub fn run(mut tasks: Tasks, ui: &mut crate::interface::Interface) -> Tasks {
    run_existing(&mut tasks);
    segmented::run(&mut tasks);
    telephony::run_if_fixture(tasks, ui)
}
// Retire this phase's large trusted Shell before constructing the independent
// Runtime fixture. Inlining retains its stack slot throughout both phases.
#[inline(never)]
fn run_existing(tasks: &mut Tasks) {
    let mut shell = Shell::new();
    for (mode, _ec, _fsc, name) in [
        (1, 0x24, 15, "kernel-read-denied"),
        (2, 0x24, 15, "kernel-write-denied"),
        (
            3,
            0x24,
            if cfg!(feature = "fine-mapping-selftest") {
                15
            } else {
                14
            },
            "mmio-write-denied",
        ),
        (4, 0x20, 15, "stack-execute-denied"),
        (5, 0x24, 7, "stack-guard"),
    ] {
        let result = tasks.run(&mut shell, App::Atlas, mode, 0);
        match result {
            Outcome::Fault { syndrome, .. } => {
                #[cfg(target_arch = "aarch64")]
                {
                    assert_eq!(syndrome >> 26, _ec, "{name}: {result:?}");
                    assert_eq!(syndrome & 63, _fsc, "{name}: {result:?}");
                }
                #[cfg(target_arch = "x86_64")]
                {
                    let expected = match mode {
                        1 => 5,
                        2 | 3 => 7,
                        4 => 21,
                        5 => 4,
                        _ => unreachable!(),
                    };
                    assert_eq!(syndrome >> 32, 14, "{name}: #PF required: {result:?}");
                    assert_eq!(syndrome & 0xffff_ffff, expected, "{name}: PFEC: {result:?}");
                }
                let _ = writeln!(Console, "EL0_FAULT {name}: {result:?}");
            }
            _ => panic!("{name}: {result:?}"),
        }
        passed(name);
    }
    exit(
        tasks,
        &mut shell,
        App::Atlas,
        6,
        0,
        0,
        "syscall-pointer-validation",
    );
    let start = timer::ticks();
    assert_eq!(tasks.run(&mut shell, App::Atlas, 7, 0), Outcome::Timeout);
    assert!(
        timer::ticks() - start < timer::frequency(),
        "timer did not preempt within one second"
    );
    passed("infinite-loop-preempted");
    exit(
        tasks,
        &mut shell,
        App::Atlas,
        8,
        0x1234,
        0,
        "private-atlas-write",
    );
    exit(
        tasks,
        &mut shell,
        App::Notes,
        9,
        0,
        0,
        "private-notes-initially-zero",
    );
    exit(
        tasks,
        &mut shell,
        App::Notes,
        8,
        0x5678,
        0,
        "private-notes-write",
    );
    exit(
        tasks,
        &mut shell,
        App::Atlas,
        9,
        0,
        0x1234,
        "private-atlas-survives-switch",
    );
    exit(
        tasks,
        &mut shell,
        App::Notes,
        9,
        0,
        0x5678,
        "private-notes-survives-switch",
    );
    let foreign = tasks.physical_image(App::Notes);
    let evicted = tasks.physical_image(App::Atlas);
    tasks.evict(App::Atlas);
    for offset in 0..gen_abi::IMAGE_SIZE + gen_abi::STACK_SIZE {
        // The resident's fixed backing remains mapped to EL1 after eviction.
        // Volatile reads verify erasure before any subsequent loader can zero it.
        assert_eq!(
            unsafe { (evicted as *const u8).add(offset).read_volatile() },
            0
        );
    }
    exit(
        tasks,
        &mut shell,
        App::Atlas,
        9,
        0,
        0,
        "resident-eviction-clears-private-image",
    );
    exit(
        tasks,
        &mut shell,
        App::Notes,
        9,
        0,
        0x5678,
        "resident-eviction-preserves-other-image",
    );
    let foreign_fault = tasks.run(&mut shell, App::Atlas, 10, foreign);
    #[cfg(target_arch = "aarch64")]
    assert!(
        matches!(foreign_fault,Outcome::Fault{syndrome,..}if syndrome>>26==0x24&&syndrome&63==15)
    );
    #[cfg(target_arch = "x86_64")]
    assert!(
        matches!(foreign_fault,Outcome::Fault{syndrome,..}if syndrome>>32==14&&syndrome&0xffff_ffff==5)
    );
    passed("foreign-physical-alias-denied");
    exit(
        tasks,
        &mut shell,
        App::Atlas,
        11,
        0,
        -13,
        "locked-service-denied",
    );
    for command in ["unlock", "app notes", "select files-write", "allow once 60"] {
        admin(&mut shell, command);
    }
    exit(
        tasks,
        &mut shell,
        App::Atlas,
        11,
        App::Notes.index() as u64,
        -13,
        "caller-spoof-denied",
    );
    exit(
        tasks,
        &mut shell,
        App::Notes,
        11,
        0,
        0,
        "one-shot-service-allowed",
    );
    exit(
        tasks,
        &mut shell,
        App::Notes,
        11,
        0,
        -13,
        "one-shot-service-consumed",
    );
    for command in ["app atlas", "select files-write", "allow always 60"] {
        admin(&mut shell, command);
    }
    exit(
        tasks,
        &mut shell,
        App::Atlas,
        11,
        0,
        0,
        "service-note-stored",
    );
    for command in [
        "select files-read",
        "allow always 60",
        "select share",
        "allow always 60",
        "share-grant capture text 60",
    ] {
        admin(&mut shell, command);
    }
    exit(
        tasks,
        &mut shell,
        App::Atlas,
        12,
        App::Notes.index() as u64,
        -13,
        "wrong-recipient-denied",
    );
    exit(
        tasks,
        &mut shell,
        App::Atlas,
        12,
        App::Capture.index() as u64,
        0,
        "exact-recipient-delivered",
    );
    exit(
        tasks,
        &mut shell,
        App::Capture,
        13,
        0,
        -13,
        "inbox-read-denied",
    );
    for command in ["app capture", "select files-read", "allow once 60"] {
        admin(&mut shell, command);
    }
    exit(
        tasks,
        &mut shell,
        App::Capture,
        13,
        0,
        17,
        "inbox-read-authorized",
    );
    exit(
        tasks,
        &mut shell,
        App::Capture,
        13,
        0,
        -13,
        "inbox-one-shot-consumed",
    );
    for command in ["app atlas", "share-revoke capture text"] {
        admin(&mut shell, command);
    }
    exit(
        tasks,
        &mut shell,
        App::Atlas,
        12,
        App::Capture.index() as u64,
        -13,
        "share-revocation-enforced",
    );
    for command in ["select files-write", "kill on"] {
        admin(&mut shell, command);
    }
    exit(
        tasks,
        &mut shell,
        App::Atlas,
        11,
        0,
        -13,
        "kill-switch-enforced",
    );
    for command in ["kill off", "deny"] {
        admin(&mut shell, command);
    }
    exit(
        tasks,
        &mut shell,
        App::Atlas,
        11,
        0,
        -13,
        "rule-revocation-enforced",
    );
    use gen_desktop::data::{Field, Text, Value};
    exit(
        tasks,
        &mut shell,
        App::Notes,
        14,
        0,
        -13,
        "widget-default-deny",
    );
    shell
        .widget_share(Field::NotePreview, true, timer::seconds())
        .unwrap();
    exit(
        tasks,
        &mut shell,
        App::Atlas,
        14,
        App::Notes.index() as u64,
        -13,
        "widget-publisher-identity",
    );
    exit(
        tasks,
        &mut shell,
        App::Notes,
        14,
        0,
        0,
        "widget-typed-publication",
    );
    assert_eq!(
        shell.widget_value(Field::NotePreview, timer::seconds()),
        Ok(Value::Text(Text::new("shared by EL0").unwrap()))
    );
    shell
        .widget_share(Field::NotePreview, false, timer::seconds())
        .unwrap();
    exit(tasks, &mut shell, App::Notes, 14, 0, -13, "widget-revoked");
    shell
        .widget_share(Field::NotePreview, true, timer::seconds())
        .unwrap();
    admin(&mut shell, "lock");
    exit(tasks, &mut shell, App::Notes, 14, 0, -13, "widget-locked");
    admin(&mut shell, "unlock");
    exit(
        tasks,
        &mut shell,
        App::Notes,
        15,
        0,
        -14,
        "widget-pointer-checked",
    );
    exit(
        tasks,
        &mut shell,
        App::Notes,
        16,
        0,
        -22,
        "widget-envelope-checked",
    );
    // SAFETY: all invocations returned; erase test data before normal boot.
    unsafe {
        tasks.reset();
    }
    passed("complete");
}
