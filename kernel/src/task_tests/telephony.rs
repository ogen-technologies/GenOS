//! Disposable real-disk Runtime plus actual EL0 SVC21–24 probes. A disk is
//! never formatted without both the exact size and the whole-sector sentinel.
use super::{AUDIT_USER_IO, DEVICE_IO};
use crate::{
    console::Console,
    platform,
    task::{Outcome, Tasks},
    timer,
};
use alloc::boxed::Box;
use core::{fmt::Write, sync::atomic::Ordering};
use gen_abi::syscall::*;
use gen_app_contract::{
    AppId, AppInstanceId, Mode, Resource, Rule, Subject, telephony_request::IntentId,
};
use gen_hal::{
    Platform,
    services::{BlockDevice, SECTOR_SIZE},
};
use gen_runtime::{
    Runtime,
    communication_store::{OutgoingContext, State},
};
use gen_shell::Shell;

const SENTINEL: &[u8] = b"OGEN DISPOSABLE EL0 TELEPHONY FIXTURE v1\n";

struct Probe<'a> {
    tasks: &'a mut Tasks,
    shell: Box<Shell>,
    runtime: Box<Runtime<platform::Block>>,
}

// Retire each constructor's scratch before the next phase. The fixture retains
// pointers to its large owners rather than several by-value staging copies on
// the guarded bootstrap stack; the production owners and capacities are intact.
#[inline(never)]
fn fixture_shell() -> Box<Shell> {
    Box::write(Box::<Shell>::new_uninit(), Shell::new())
}

#[inline(never)]
fn fixture_runtime(disk: platform::Block) -> Box<Runtime<platform::Block>> {
    Box::write(
        Box::<Runtime<platform::Block>>::new_uninit(),
        Runtime::format_for(disk, crate::service::execution_target()).expect("fixture format"),
    )
}

#[inline(never)]
fn finish_fixture(
    shell: Box<Shell>,
    runtime: Box<Runtime<platform::Block>>,
    tasks: Tasks,
    ui: &mut crate::interface::Interface,
) -> ! {
    crate::service::vault_loss_probe(*shell, *runtime, tasks, ui)
}

impl Probe<'_> {
    fn invoke(&mut self, instance: AppInstanceId, mode: u64, argument: u64) -> i64 {
        let before = DEVICE_IO.load(Ordering::Relaxed);
        AUDIT_USER_IO.store(true, Ordering::Release);
        let result = self.tasks.run_telephony_probe(
            &mut self.shell,
            &mut self.runtime,
            instance,
            mode,
            argument,
        );
        AUDIT_USER_IO.store(false, Ordering::Release);
        assert_eq!(
            DEVICE_IO.load(Ordering::Relaxed),
            before,
            "EL0 invocation performed I/O"
        );
        match result {
            Outcome::Exit(value) => value,
            other => panic!("telephony EL0 probe {mode}: {other:?}"),
        }
    }
    fn expect(
        &mut self,
        instance: AppInstanceId,
        mode: u64,
        argument: u64,
        expected: i64,
        name: &str,
    ) {
        assert_eq!(self.invoke(instance, mode, argument), expected, "{name}");
        passed(name);
    }
    fn token(&mut self, instance: AppInstanceId) -> IntentId {
        let mut bytes = [0; 16];
        bytes[..8].copy_from_slice(&(self.invoke(instance, 107, 0) as u64).to_le_bytes());
        bytes[8..].copy_from_slice(&(self.invoke(instance, 108, 0) as u64).to_le_bytes());
        IntentId::from_bytes(bytes).unwrap()
    }
    fn install_token(&mut self, instance: AppInstanceId, intent: IntentId) {
        let bytes = intent.to_bytes();
        assert_eq!(
            self.invoke(
                instance,
                109,
                u64::from_le_bytes(bytes[..8].try_into().unwrap())
            ),
            0
        );
        assert_eq!(
            self.invoke(
                instance,
                110,
                u64::from_le_bytes(bytes[8..].try_into().unwrap())
            ),
            0
        );
    }
    fn calls_rule(&mut self, mode: Mode) {
        for resource in [Resource::Calls, Resource::Cellular, Resource::Microphone] {
            self.shell
                .trusted_applications_mut()
                .trusted_policy_mut()
                .set_rule(
                    Subject::Phone,
                    resource,
                    Rule::new(mode, None),
                    timer::seconds(),
                )
                .unwrap();
        }
    }
}
fn passed(name: &str) {
    let _ = writeln!(Console, "EL0_TELEPHONY {name}: PASS");
}
pub(super) fn run_if_fixture(mut tasks: Tasks, ui: &mut crate::interface::Interface) -> Tasks {
    // SAFETY: this runs before the service takes ownership, only in the
    // dedicated QEMU selftest image. The fixture branch halts before bootstrap.
    let Ok(mut disk) = (unsafe { platform::Active::init_block() }) else {
        return tasks;
    };
    let mut marker = [0; SECTOR_SIZE];
    let mut expected = [0; SECTOR_SIZE];
    expected[..SENTINEL.len()].copy_from_slice(SENTINEL);
    if disk.sector_count() != 8192
        || disk.read_sector(0, &mut marker).is_err()
        || marker != expected
    {
        let _ = writeln!(Console, "EL0_TELEPHONY fixture-refused: no writes");
        crate::halt();
    }
    passed("disposable-disk-sentinel");
    // The normal formatter correctly refuses any nonblank volume. The exact
    // whole-sector sentinel above authorizes erasing only this fixture marker,
    // before invoking that unmodified formatter on the otherwise blank disk.
    disk.write_sector(0, &[0; SECTOR_SIZE])
        .expect("erase fixture marker");
    disk.flush().expect("flush fixture marker");
    let mut probe = Probe {
        tasks: &mut tasks,
        shell: fixture_shell(),
        runtime: fixture_runtime(disk),
    };
    let mut secret = *b"OGEN test only password";
    probe
        .runtime
        .provision(
            probe.shell.trusted_applications_mut(),
            &mut secret,
            timer::seconds(),
        )
        .expect("fixture provision");
    #[cfg(target_arch = "x86_64")]
    native_builtin_notes(&mut probe);
    assert!(secret.iter().all(|b| *b == 0));
    probe
        .runtime
        .prepare_telephony_intents(AppId::Phone)
        .unwrap();
    let phone = probe
        .shell
        .trusted_applications_mut()
        .launch(AppId::Phone, timer::seconds())
        .unwrap();
    let atlas = probe
        .shell
        .trusted_applications_mut()
        .launch(AppId::Atlas, timer::seconds())
        .unwrap();

    probe.expect(phone, 100, 0, 0, "pointers-guards-overflow-readonly");
    probe.expect(phone, 101, 0, 0, "wire-length-magic-null-token");
    // The invalid destinations above must not consume any of the eight
    // tokens prepared outside EL0. Exhaustion is explicit and has no RNG I/O.
    let mut issued = [None; 8];
    for slot in &mut issued {
        assert_eq!(probe.invoke(phone, 102, 0), 16);
        *slot = Some(probe.token(phone));
    }
    probe.expect(phone, 102, 0, EBUSY, "prepared-pool-exhaustion-no-io");
    for intent in issued.into_iter().flatten() {
        probe
            .runtime
            .cancel_telephony_intent(probe.shell.applications(), phone, intent, timer::seconds())
            .unwrap();
    }
    probe
        .runtime
        .prepare_telephony_intents(AppId::Phone)
        .unwrap();
    probe.expect(phone, 102, 0, 16, "intent-mint-authenticated");
    probe.expect(phone, 104, 0, 0, "unused-intent-status");
    probe.expect(
        phone,
        105,
        Subject::Phone.index() as u64,
        EACCES,
        "permissions-required",
    );
    let token = probe.token(phone);
    probe.install_token(atlas, token);
    probe.expect(atlas, 104, 0, ESTALE, "foreign-owner-status-denied");
    probe.expect(
        atlas,
        103,
        Subject::Phone.index() as u64,
        ESTALE,
        "foreign-owner-cancel-denied",
    );
    probe.expect(
        atlas,
        105,
        Subject::Phone.index() as u64,
        ESTALE,
        "caller-register-spoof-denied",
    );
    probe.expect(phone, 103, 0, 0, "unused-intent-cancel");
    probe.expect(phone, 103, 0, ESTALE, "canceled-intent-cannot-cancel-again");
    probe.expect(phone, 105, 0, ESTALE, "canceled-intent-cannot-submit");
    probe.expect(phone, 114, 0, ESTALE, "invented-intent-denied");

    probe.calls_rule(Mode::Always);
    probe.expect(phone, 102, 0, 16, "new-explicit-intent");
    let queued = probe.invoke(phone, 105, Subject::Atlas.index() as u64);
    assert!(queued > 0);
    passed("submit-is-admission-only");
    probe.expect(phone, 105, 0, queued, "same-intent-replay-single-queue");
    probe.expect(phone, 106, 0, EINVAL, "same-intent-changed-payload-denied");
    probe.expect(phone, 113, 0, 0, "queued-status-is-not-delivered");
    probe.expect(phone, 111, 0, 48, "overlapping-status-buffers");
    probe.expect(phone, 103, 0, EBUSY, "admitted-intent-cancel-refused");
    let submission = probe
        .runtime
        .take_telephony_request(probe.shell.trusted_applications_mut(), timer::seconds())
        .unwrap()
        .unwrap();
    assert_eq!(submission.id, queued as u64);
    assert_eq!(submission.owner, AppId::Phone);
    let intent = submission.intent.unwrap();
    assert_eq!(intent, probe.token(phone));
    let saved = probe
        .runtime
        .save_outgoing_intent_identified(
            submission.owner,
            intent,
            &submission.request,
            OutgoingContext {
                subscription: 1,
                stable_sim: [2; 32],
                modem_identity: [3; 32],
                at: timer::seconds(),
            },
        )
        .unwrap();
    assert!(saved.created);
    probe
        .runtime
        .update_communication_status(saved.id, State::InFlight)
        .unwrap();
    probe
        .runtime
        .update_communication_status(saved.id, State::Ended)
        .unwrap();
    probe.expect(phone, 112, 0, 0, "durable-status-warm-cache-only");
    probe.expect(
        phone,
        105,
        0,
        EBUSY,
        "durable-intent-reconcile-without-replay",
    );
    probe.expect(phone, 103, 0, EBUSY, "durable-intent-cancel-refused");
    assert!(
        probe
            .runtime
            .take_telephony_request(probe.shell.trusted_applications_mut(), timer::seconds())
            .unwrap()
            .is_none()
    );

    probe.expect(phone, 102, 0, 16, "permission-revocation-intent");
    probe.calls_rule(Mode::Deny);
    probe.expect(phone, 105, 0, EACCES, "permission-revoked-before-submit");
    probe.expect(phone, 103, 0, 0, "revoked-request-can-be-abandoned");
    probe
        .runtime
        .prepare_telephony_intents(AppId::Messages)
        .unwrap();
    let messages = probe
        .shell
        .trusted_applications_mut()
        .launch(AppId::Messages, timer::seconds())
        .unwrap();
    probe.expect(messages, 102, 0, 16, "sms-intent-mint");
    probe.expect(messages, 115, 0, EACCES, "sms-send-permission-required");
    probe
        .shell
        .trusted_applications_mut()
        .trusted_policy_mut()
        .set_rule(
            Subject::Messages,
            Resource::MessagesSend,
            Rule::new(Mode::Always, None),
            timer::seconds(),
        )
        .unwrap();
    probe.expect(messages, 115, 0, EACCES, "sms-cellular-permission-required");
    probe
        .shell
        .trusted_applications_mut()
        .trusted_policy_mut()
        .set_rule(
            Subject::Messages,
            Resource::Cellular,
            Rule::new(Mode::Always, None),
            timer::seconds(),
        )
        .unwrap();
    assert!(probe.invoke(messages, 115, Subject::Phone.index() as u64) > 0);
    probe.expect(messages, 113, 0, 0, "sms-queued-not-delivered");
    probe
        .shell
        .trusted_applications_mut()
        .trusted_policy_mut()
        .set_kill(Resource::MessagesSend, true, timer::seconds())
        .unwrap();
    assert!(
        probe
            .runtime
            .take_telephony_request(probe.shell.trusted_applications_mut(), timer::seconds())
            .unwrap()
            .is_none()
    );
    probe.expect(
        messages,
        104,
        0,
        ESTALE,
        "sms-queued-revocation-prevents-handoff",
    );
    // ABI25 uses the same real EL0 invocation and device-I/O auditor.
    let notes = probe
        .shell
        .trusted_applications_mut()
        .launch(AppId::Notes, timer::seconds())
        .unwrap();
    assert_eq!(probe.invoke(notes, 116, 0), 0);
    let _ = writeln!(Console, "EL0_NOTIFICATION pointers-and-wire: PASS");
    assert_eq!(probe.invoke(notes, 117, 0), EACCES);
    let _ = writeln!(Console, "EL0_NOTIFICATION permission-required: PASS");
    probe
        .shell
        .trusted_applications_mut()
        .trusted_policy_mut()
        .set_rule(
            Subject::Notes,
            Resource::Notifications,
            Rule::new(Mode::Always, None),
            timer::seconds(),
        )
        .unwrap();
    assert!(probe.invoke(notes, 117, Subject::Atlas.index() as u64) > 0);
    let mut center = gen_runtime::notifications::Center::default();
    assert!(
        probe
            .runtime
            .process_notification(
                probe.shell.trusted_applications_mut(),
                &mut center,
                timer::seconds()
            )
            .unwrap()
    );
    assert!(probe.invoke(notes, 118, Subject::Atlas.index() as u64) > 0);
    assert!(
        probe
            .runtime
            .process_notification(
                probe.shell.trusted_applications_mut(),
                &mut center,
                timer::seconds()
            )
            .unwrap()
    );
    let projection = center.project(true, 1);
    let entry = projection.entries.iter().flatten().next().unwrap();
    assert_eq!(entry.source, AppId::Notes);
    assert_eq!(entry.body.as_str(), "hello");
    assert_eq!(
        entry.target,
        gen_app_contract::notifications::Target::Application {
            application: AppId::Notes,
            channel: 1
        }
    );
    let _ = writeln!(
        Console,
        "EL0_NOTIFICATION authentic-owner-background-commit: PASS"
    );
    drop(projection);
    drop(center);
    probe
        .shell
        .trusted_applications_mut()
        .stop(phone, false, timer::seconds())
        .unwrap();
    probe.expect(phone, 102, 0, ESTALE, "stopped-caller-instance-denied");
    probe
        .runtime
        .lock(probe.shell.trusted_applications_mut(), timer::seconds())
        .unwrap();
    assert!(!probe.runtime.unlocked());
    assert!(probe.shell.policy().locked());
    probe.expect(phone, 104, 0, EACCES, "vault-lock-retires-intent-access");
    // Reopen only this disposable fixture, outside EL0, so the real Service
    // guard can exercise an unexpected vault loss while policy is unlocked.
    let mut secret = *b"OGEN test only password";
    probe
        .runtime
        .unlock(
            probe.shell.trusted_applications_mut(),
            &mut secret,
            timer::seconds(),
        )
        .unwrap();
    probe
        .shell
        .trusted_applications_mut()
        .launch(AppId::Phone, timer::seconds())
        .unwrap();
    let Probe { shell, runtime, .. } = probe;
    // Unique Tasks and block ownership transfer; the helper terminates before
    // bootstrap, and no second init() or copied owner is ever constructed.
    finish_fixture(shell, runtime, tasks, ui);
}

#[cfg(target_arch = "x86_64")]
fn native_builtin_notes(probe: &mut Probe<'_>) {
    use gen_app_contract::scene::{AppEvent, Insets, NodeKind, ViewportMetrics};
    let instance = probe
        .shell
        .trusted_applications_mut()
        .launch(AppId::Notes, timer::seconds())
        .expect("builtin Notes instance");
    let viewport = ViewportMetrics {
        width: 1280,
        height: 640,
        insets: Insets::default(),
        scale_milli: 1000,
        text_scale_milli: 1000,
        revision: 1,
    };
    let fixture =
        gen_app_contract::Text::new("Native Notes stack fixture").expect("bounded public fixture");
    // Exercise both absence and decode of an existing private record on the
    // actual guarded EL0 stack. Composition-only host tests cannot detect a
    // constructor or serialized scratch remaining live across these calls.
    for (index, event) in [
        AppEvent::Start,
        AppEvent::TextChanged(1, fixture),
        AppEvent::Start,
    ]
    .into_iter()
    .enumerate()
    {
        let request = index as u64 + 1;
        probe
            .tasks
            .presentations
            .admit(instance, request)
            .expect("builtin Notes request");
        probe
            .tasks
            .presentations
            .update(instance, request, viewport)
            .expect("builtin desktop viewport");
        assert_eq!(
            probe
                .tasks
                .run_builtin(&mut probe.shell, Some(&mut probe.runtime), instance, event),
            Outcome::Exit(0),
            "real builtin Notes uses its guarded 16KiB stack"
        );
        let mut scene = probe
            .tasks
            .take_scene()
            .expect("builtin Notes published a scene");
        assert_eq!(scene.viewport, Some(viewport));
        let editor = scene
            .nodes
            .iter()
            .flatten()
            .find(|n| n.id == 1 && n.kind == NodeKind::TextArea)
            .expect("Notes must show its actual editor, not an unavailable/lock surface");
        assert_eq!(
            editor.text.as_str(),
            if index == 0 { "" } else { fixture.as_str() },
            "Notes must save and reload its private document"
        );
        scene.clear();
    }
    let _ = writeln!(Console, "EL0_BUILTIN Notes desktop / 16KiB stack / PASS");
}
