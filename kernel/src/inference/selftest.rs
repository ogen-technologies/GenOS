use super::*;
fn syscall_checkpoint(runner: &mut Runner) {
    let _guard = crate::scheduler::InterruptGuard::new();
    let original = unsafe { core::ptr::read(core::ptr::addr_of!((*runner.pointer).frame)) };
    let mut frame = Frame {
        registers: [0; 32],
        pc: capsule::BASE + 2,
        status: 0x23,
        flags: 0x202,
        sp: capsule::STACK + STACK_BYTES - 4096,
        ss: 0x1b,
    };
    frame.registers[1] = 0;
    frame.registers[2] = capsule::STACK;
    frame.registers[3] = 7;
    unsafe {
        (*runner.pointer).deadline = 0;
    }
    ACTIVE.store(runner.pointer, Ordering::Release);
    assert_eq!(syscall(&mut frame), 0);
    assert_eq!(unsafe { (*runner.pointer).input_at }, 0);
    assert_eq!(unsafe { (*runner.pointer).frame.pc }, capsule::BASE);
    assert_eq!(unsafe { (*runner.pointer).frame.registers[0] }, 0);
    // The hardware re-executes the two-byte instruction after resume.
    frame.pc += 2;
    unsafe {
        (*runner.pointer).deadline = u64::MAX;
    }
    assert_ne!(syscall(&mut frame), 0);
    assert_eq!(frame.registers[0], 7);
    assert_eq!(unsafe { (*runner.pointer).input_at }, 7);
    assert_eq!(
        unsafe { core::slice::from_raw_parts(capsule::STACK as *const u8, 7) },
        b"OGIQ000"
    );
    unsafe {
        (*runner.pointer).deadline = 0;
    }
    assert!(interrupt(&mut frame));
    assert_eq!(unsafe { (*runner.pointer).frame.pc }, capsule::BASE + 2);
    assert_eq!(unsafe { (*runner.pointer).frame.registers[0] }, 7);
    assert_eq!(unsafe { (*runner.pointer).input_at }, 7);
    let original_mmap = unsafe { (*runner.pointer).next_mmap };
    unsafe {
        (*runner.pointer).deadline = u64::MAX;
    }
    for fd in [u64::MAX, u64::from(u32::MAX), 3] {
        frame.registers.fill(0);
        frame.registers[0] = 9;
        frame.registers[2] = 4096;
        frame.registers[3] = 3;
        frame.registers[8] = fd;
        frame.registers[9] = 0x22;
        assert_ne!(syscall(&mut frame), 0);
        if fd == 3 {
            assert_eq!(frame.registers[0] as i64, -13);
        } else {
            let address = frame.registers[0];
            assert!(
                (capsule::PRIVATE..capsule::PRIVATE + gen_inference::PRIVATE_BYTES)
                    .contains(&address)
            );
            frame.registers[0] = 11;
            frame.registers[1] = address;
            assert_ne!(syscall(&mut frame), 0);
            assert_eq!(frame.registers[0], 0);
        }
    }
    ACTIVE.store(core::ptr::null_mut(), Ordering::Release);
    unsafe {
        (*runner.pointer).frame = original;
        (*runner.pointer).input_at = 0;
        (*runner.pointer).next_mmap = original_mmap;
        core::ptr::write_bytes(capsule::STACK as *mut u8, 0, 7);
    }
    let _ = writeln!(Console, "INFERENCE: expired syscall replayed exactly once");
    let _ = writeln!(Console, "INFERENCE: canonical mmap descriptors accepted");
}
pub fn run(tasks: &mut crate::task::Tasks, shell: &mut gen_shell::Shell) {
    let mut runner = Runner::load().expect("inference source/model/ownership");
    runner.begin(b"<|im_start|>system\nYou are the local OGEN UI router. Goal: open settings. Return JSON only, no extra fields. Exact shape: {\"schema\":1,\"kind\":\"tools\",\"calls\":[{\"tool\":\"os.navigate\",\"intention\":\"Open settings\",\"args\":{\"screen\":\"settings\"}}]}<|im_end|>\n<|im_start|>user\nOpen settings.<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n",br#"{"type":"object","additionalProperties":true}"#,crate::service::epoch()).expect("inference fixture");
    syscall_checkpoint(&mut runner);
    let started = timer::microseconds();
    let mut checked = false;
    loop {
        let result = runner
            .run_step(crate::service::epoch(), 5000)
            .expect("bounded inference step");
        match result {
            Outcome::Suspended => {
                if !checked && unsafe { (*runner.pointer).pages.iter().any(|bits| *bits != 0) } {
                    // Reuse the actual legacy owner and return stack. The AI
                    // continuation and private pages remain retained for resume.
                    for address in [capsule::BASE, capsule::STACK, capsule::PRIVATE] {
                        assert!(
                            matches!(
                                tasks.run(shell, gen_policy::App::Atlas, 10, address),
                                crate::task::Outcome::Fault { .. }
                            ),
                            "legacy read AI memory"
                        );
                    }
                    assert!(
                        matches!(
                            tasks.run(shell, gen_policy::App::Atlas, 18, 0),
                            crate::task::Outcome::Fault { .. }
                        ),
                        "legacy native syscall"
                    );
                    unsafe {
                        tasks.reset();
                    }
                    checked = true;
                    let _ = writeln!(
                        Console,
                        "INFERENCE: legacy retained-memory and unowned-SYSCALL denied"
                    );
                }
                if runner.stats().0.is_multiple_of(1000) {
                    let _ = writeln!(
                        Console,
                        "INFERENCE: native suspended steps={}",
                        runner.stats().0
                    );
                }
            }
            Outcome::Exited(0) => break,
            other => {
                let (steps, cpu, max) = runner.stats();
                let _ = writeln!(
                    Console,
                    "INFERENCE: failed steps={} cpu_us={} max_step_us={}",
                    steps, cpu, max
                );
                let _ = writeln!(Console, "INFERENCE SELFTEST FAILED: {:?}", other);
                crate::halt();
            }
        }
        if timer::microseconds().saturating_sub(started) > 300_000_000 {
            let _ = writeln!(Console, "INFERENCE SELFTEST FAILED: total fixture deadline");
            crate::halt();
        }
    }
    let output = runner.output();
    assert!(
        checked,
        "real legacy probes must execute after private pages exist"
    );
    assert!(output.len() >= 48 && &output[..4] == b"OGIF");
    assert_eq!(u32::from_le_bytes(output[8..12].try_into().unwrap()), 0);
    let bytes = u32::from_le_bytes(output[16..20].try_into().unwrap()) as usize;
    assert_eq!(output.len(), 48 + bytes);
    let text = core::str::from_utf8(&output[48..]).expect("inference UTF8");
    let _ = writeln!(Console, "INFERENCE PUBLIC FIXTURE: {}", text);
    let (steps, cpu, max) = runner.stats();
    let _ = writeln!(
        Console,
        "INFERENCE: steps={} cpu_us={} max_step_us={}",
        steps, cpu, max
    );
    runner.cancel();
    assert!(runner.output().is_empty());
    while !runner.poll_cancel() {}
    drop(runner);
    assert!(poll_abandoned_retirement());
    let _ = writeln!(
        Console,
        "INFERENCE SELFTEST: exact native Qwen completed / bounded capsule / erased / no actions executed"
    );
    crate::halt();
}
