//! Only lifecycle/port instruments, no simulated microphone or recognizer.
use gen_system::{
    Error,
    assistant::{Budget, Consent, Environment, Execution, Isolation, Requirements, voice::*},
};
fn requirements(voice: bool) -> Requirements {
    Requirements {
        memory_bytes: 1_000_000,
        cpu_millis_per_second: 100,
        execution: Execution::Cpu,
        voice,
        max_step_us: 1000,
    }
}
fn environment(now_ms: u64) -> Environment {
    Environment {
        budget: Budget {
            memory_bytes: 2_000_000,
            cpu_millis_per_second: 100,
            accelerator: false,
            microphone: true,
            isolation: Isolation::UserTask,
            max_step_us: 1000,
        },
        consent: Consent {
            enabled: true,
            microphone: true,
        },
        unlocked: true,
        security_epoch: 4,
        now_ms,
    }
}
fn capabilities() -> Capabilities {
    Capabilities {
        generation: 1,
        capture: true,
        playback: true,
        asr: true,
        tts: true,
        cancellable: true,
        format: Some(Format::PCM16_MONO),
    }
}
#[test]
fn no_driver_or_engine_never_advertises_voice_and_wake_word_is_off() {
    let gate = Gate::new();
    let env = environment(0);
    let caps = capabilities();
    assert!(
        !gate
            .projection(
                Capabilities::NONE,
                Some(requirements(true)),
                Some(requirements(false)),
                env
            )
            .listen
    );
    assert!(!gate.projection(caps, None, None, env).listen);
    assert!(!gate.projection(caps, None, None, env).speak);
    assert_eq!(
        gate.projection(caps, None, None, env).wake_word,
        WakeWord::Disabled
    );
    let mut denied = env;
    denied.consent.microphone = false;
    assert!(
        !gate
            .projection(caps, Some(requirements(true)), None, denied)
            .listen
    );
    denied = env;
    denied.budget.memory_bytes = requirements(true).memory_bytes;
    assert!(
        !gate
            .projection(caps, Some(requirements(true)), None, denied)
            .listen
    );
    denied = env;
    denied.budget.microphone = false;
    assert!(
        !gate
            .projection(caps, Some(requirements(true)), None, denied)
            .listen
    );
    assert!(staging_bytes() <= 8192);
}
#[test]
fn pcm_is_bounded_backpressured_and_cleared_before_cancel_ack() {
    let mut gate = Gate::new();
    let caps = capabilities();
    let ticket = gate
        .begin(
            Operation::Listen,
            caps,
            Some(requirements(true)),
            environment(0),
        )
        .unwrap();
    for _ in 0..AUDIO_CHUNKS {
        gate.push(ticket, &[7; CHUNK_SAMPLES], false, caps, environment(1))
            .unwrap();
    }
    assert_eq!(
        gate.push(ticket, &[8], false, caps, environment(1)),
        Err(Error::Busy)
    );
    assert_eq!(gate.pending_chunks(), AUDIO_CHUNKS);
    let mut locked = environment(2);
    locked.unlocked = false;
    assert_eq!(gate.observe(ticket, caps, locked), Err(Error::Denied));
    assert_eq!(gate.pending_chunks(), 0);
    assert!(
        !gate
            .finish_retirement(ticket, Cancellation::Complete, Cancellation::Pending, 3)
            .unwrap()
    );
    assert_eq!(gate.deadline_ms(), Some(10002));
    assert!(
        !gate
            .projection(caps, Some(requirements(true)), None, environment(3))
            .listen
    );
    assert!(
        gate.finish_retirement(ticket, Cancellation::Complete, Cancellation::Complete, 4)
            .unwrap()
    );
    assert_eq!(gate.deadline_ms(), None);
    let next = gate
        .begin(
            Operation::Listen,
            caps,
            Some(requirements(true)),
            environment(5),
        )
        .unwrap();
    assert_ne!(ticket, next);
    assert_eq!(
        gate.observe(ticket, caps, environment(5)),
        Err(Error::Denied)
    );
    gate.push(next, &[1], true, caps, environment(5)).unwrap();
}
#[test]
fn late_transcript_or_changed_epoch_device_or_budget_cannot_publish_private_text() {
    for revoke in 0..3 {
        let mut gate = Gate::new();
        let caps = capabilities();
        let ticket = gate
            .begin(
                Operation::Listen,
                caps,
                Some(requirements(true)),
                environment(0),
            )
            .unwrap();
        gate.push(ticket, &[3], true, caps, environment(1)).unwrap();
        let mut scratch = [4; CHUNK_SAMPLES];
        gate.take(ticket, &mut scratch, caps, environment(1))
            .unwrap();
        let mut env = environment(2);
        let mut current = caps;
        if revoke == 0 {
            env.security_epoch += 1;
        } else if revoke == 1 {
            current.generation += 1;
        } else {
            env.budget.cpu_millis_per_second = 0;
        }
        assert_eq!(
            gate.transcript(ticket, "private transcript", current, env),
            Err(Error::Denied)
        );
        assert_eq!(
            gate.take(ticket, &mut scratch, current, env),
            Err(Error::Denied)
        );
        assert!(scratch.iter().all(|sample| *sample == 0));
    }
}
#[test]
fn transcript_is_text_only_and_tts_needs_its_own_real_output_capabilities() {
    let caps = capabilities();
    let mut gate = Gate::new();
    let ticket = gate
        .begin(
            Operation::Listen,
            caps,
            Some(requirements(true)),
            environment(0),
        )
        .unwrap();
    gate.push(ticket, &[1, 2], true, caps, environment(1))
        .unwrap();
    let mut scratch = [0; CHUNK_SAMPLES];
    assert_eq!(
        gate.take(ticket, &mut scratch, caps, environment(1)),
        Ok(Some((2, true)))
    );
    let mut text = gate
        .transcript(ticket, "Ouvrir les paramètres", caps, environment(2))
        .unwrap();
    assert_eq!(text.as_str(), "Ouvrir les paramètres");
    text.clear();
    assert!(text.is_empty());
    assert_eq!(gate.deadline_ms(), None);
    let ticket = gate
        .begin(
            Operation::Speak,
            caps,
            Some(requirements(false)),
            environment(3),
        )
        .unwrap();
    gate.push(ticket, &[1], true, caps, environment(3)).unwrap();
    assert_eq!(gate.spoken(ticket, caps, environment(3)), Err(Error::Busy));
    gate.take(ticket, &mut scratch, caps, environment(3))
        .unwrap();
    gate.spoken(ticket, caps, environment(4)).unwrap();
    assert_eq!(gate.deadline_ms(), None);
}
#[test]
fn cancellation_timeout_withdraws_readiness_without_an_idle_poll_loop() {
    let caps = capabilities();
    let mut gate = Gate::new();
    let ticket = gate
        .begin(
            Operation::Listen,
            caps,
            Some(requirements(true)),
            environment(0),
        )
        .unwrap();
    gate.retire(1).unwrap();
    assert_eq!(
        gate.finish_retirement(ticket, Cancellation::Pending, Cancellation::Pending, 10001),
        Err(Error::Unavailable)
    );
    assert_eq!(gate.deadline_ms(), None);
    assert!(
        !gate
            .projection(caps, Some(requirements(true)), None, environment(10002))
            .listen
    );
    assert_eq!(gate.retire(10002), Err(Error::Unavailable));
}
