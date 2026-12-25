use gen_graphics::{
    Command, GraphicsError, Rect, SceneFrame, pacing::*, telemetry::Distribution, virgl::Encoder,
};
#[test]
fn frame_overflow_rejects_entire_scene() {
    let mut storage = [Command::EMPTY; 2];
    let mut frame = SceneFrame::new(&mut storage, 4);
    for _ in 0..3 {
        frame.push(Command::EMPTY);
    }
    assert_eq!(frame.commands(), Err(GraphicsError::Capacity));
}
#[test]
fn clip_extremes_never_overflow_or_expand() {
    let viewport = Rect::new(0, 0, 480, 1068);
    assert_eq!(
        Rect::new(i32::MIN, 0, i32::MAX, 20)
            .intersection(viewport)
            .w,
        0
    );
    assert_eq!(
        Rect::new(400, 1000, i32::MAX, i32::MAX).intersection(viewport),
        Rect::new(400, 1000, 80, 68)
    );
}
#[test]
fn pacing_skips_late_frames_without_a_catchup_burst() {
    let mut pacer = FramePacer::new(120);
    pacer.submitted(1000);
    assert!(!pacer.ready(9000));
    pacer.submitted(35000);
    assert_eq!(pacer.missed, 3);
    assert!(!pacer.ready(35000));
    pacer.idle();
    assert!(pacer.ready(35001));
}
#[test]
fn energy_ceiling_remains_30_hz_after_lateness_quality_recovery_and_idle() {
    let mut pacer = FramePacer::new(30);
    pacer.submitted(1_000);
    assert!(!pacer.ready(34_333));
    pacer.submitted(60_000);
    assert_eq!(pacer.deadline_us(), 93_334);
    assert!(!pacer.ready(93_333));
    let mut q = AdaptiveQuality::limited(Quality::Medium, 30);
    for second in 1..=30 {
        for frame in 0..30 {
            q.sample(
                second * 1_000_000 + frame * 33_334,
                if second < 12 { 100_000 } else { 1 },
            );
            assert_eq!(q.hz, 30);
        }
    }
    pacer.idle();
    assert_eq!(pacer.deadline_us(), 93_334);
    assert!(!pacer.ready(93_333));
    assert!(pacer.ready(93_334));
    assert_eq!(pacer.hz(), 30);
}
#[test]
fn entering_energy_mode_preserves_the_last_submission_across_idle_and_profile_changes() {
    let mut pacer = FramePacer::new(120);
    pacer.submitted(10_000);
    pacer.idle();
    pacer.set_hz(30, 11_000);
    assert!(!pacer.ready(43_333));
    assert!(pacer.ready(43_334));
    pacer.submitted(43_334);
    for _ in 0..16 {
        pacer.idle();
        assert!(!pacer.ready(43_335));
    }
    pacer.set_hz(120, 44_000);
    pacer.set_hz(30, 44_001);
    assert_eq!(pacer.deadline_us(), 76_668);
}
#[test]
fn quality_requires_sustained_overload() {
    let mut quality = AdaptiveQuality::new();
    for second in 1..=3 {
        for frame in 0..120 {
            quality.sample(second * 1_000_000 + frame * 8334, 20000);
        }
    }
    assert_eq!(quality.quality, Quality::High);
    assert!(quality.sample(4_000_100, 20000));
    assert_eq!(quality.quality, Quality::Medium);
    assert_eq!(quality.hz, 120);
}
#[test]
fn idle_gaps_do_not_count_as_sustained_overload() {
    let mut quality = AdaptiveQuality::new();
    for burst in 1..=8 {
        let start = burst * 10_000_000;
        quality.sample(start, 20000);
        quality.sample(start + 1_000_000, 20000);
        quality.pause();
    }
    assert_eq!(quality.quality, Quality::High);
    assert_eq!(quality.hz, 120);
}
#[test]
fn automatic_recovery_respects_the_selected_quality_and_cadence_ceiling() {
    let mut q = AdaptiveQuality::limited(Quality::Medium, 90);
    for second in 1..=12 {
        for frame in 0..90 {
            q.sample(second * 1_000_000 + frame * 11_112, 30000);
        }
    }
    assert_eq!(q.quality, Quality::Low);
    assert_eq!(q.hz, 60);
    q.pause();
    for second in 1..=30 {
        for frame in 0..90 {
            q.sample((second + 12) * 1_000_000 + frame * 11_112, 1000);
        }
    }
    assert_eq!(q.quality, Quality::Medium);
    assert_eq!(q.hz, 90);
    let mut q = AdaptiveQuality::limited(Quality::Low, 60);
    for second in 1..=30 {
        for frame in 0..60 {
            q.sample(second * 1_000_000 + frame * 16_667, 1000);
        }
    }
    assert_eq!(q.quality, Quality::Low);
    assert_eq!(q.hz, 60);
}
#[test]
fn bounded_wire_encoding_is_atomic() {
    let mut storage = [0; 4];
    let mut encoder = Encoder::new(&mut storage);
    encoder.command(1, 2, &[3, 4]).unwrap();
    assert_eq!(encoder.command(7, 0, &[0]), Err(GraphicsError::Capacity));
    assert_eq!(encoder.words(), &[0x0002_0201, 3, 4]);
}
#[test]
fn telemetry_reports_conservative_percentiles() {
    let mut stats = Distribution::default();
    for _ in 0..95 {
        stats.record(3001);
    }
    for _ in 0..5 {
        stats.record(20000);
    }
    assert_eq!(stats.percentile_upper(95), 4000);
    assert_eq!(stats.percentile_upper(99), 20000);
}
#[test]
fn fractional_counter_ticks_never_wake_before_an_absolute_deadline() {
    for hz in [24_000_000, 62_500_000, 1_000_000_000] {
        for us in [1, 8333, 16666, 24999, 999999, 1_008_333] {
            let ticks = gen_graphics::pacing::deadline_ticks(us, hz);
            assert!(ticks * 1_000_000 / hz >= us);
            assert!((ticks - 1) * 1_000_000 / hz < us);
        }
    }
}
#[test]
fn completion_headers_reject_wrong_kind_size_flags_and_fence() {
    use gen_graphics::virtio::{Response, verify};
    let response = |kind, flags, bytes, fence| Response {
        kind,
        flags,
        bytes,
        fence,
    };
    assert!(verify(0x108, response(0x1102, 0, 40, 0), None, 4096).is_ok());
    assert!(verify(0x108, response(0x1103, 0, 40, 0), None, 4096).is_err());
    assert!(verify(0x108, response(0x1102, 0, 39, 0), None, 4096).is_err());
    assert!(verify(0x207, response(0x1100, 1, 24, 42), Some(42), 4096).is_ok());
    assert!(verify(0x207, response(0x1100, 1, 24, 41), Some(42), 4096).is_err());
    assert!(verify(0x207, response(0x1100, 3, 24, 42), Some(42), 4096).is_err());
    assert!(verify(0x207, response(0x1100, 1, 4097, 42), Some(42), 4096).is_err());
}

#[test]
fn gpu_batch_checks_the_last_request_before_consuming_any_fence() {
    use gen_graphics::virtio::{Request, validate_batch};
    let first = Request {
        kind: 0x207,
        fenced: true,
        payload: &[8, 0],
        tail: &[1, 2],
        ..Request::EMPTY
    };
    let oversized = Request {
        payload: &[0; 9],
        ..Request::EMPTY
    };
    let fence = 17;
    assert_eq!(
        validate_batch(&[first, oversized], 2, fence, 48),
        Err(GraphicsError::Capacity)
    );
    // Retry is still assigned the same fence: validation has no mutable state.
    assert_eq!(validate_batch(&[first], 2, fence, 48), Ok(18));
    assert_eq!(first.bytes(), Ok(40));
}

#[test]
fn gpu_batch_reserves_all_slots_and_all_fences_together() {
    use gen_graphics::virtio::{Request, validate_batch};
    let fenced = Request {
        fenced: true,
        ..Request::EMPTY
    };
    assert_eq!(
        validate_batch(&[], 32, 0, 4096),
        Err(GraphicsError::Invalid)
    );
    assert_eq!(
        validate_batch(&[fenced; 3], 2, 0, 4096),
        Err(GraphicsError::Busy)
    );
    assert_eq!(
        validate_batch(&[fenced; 2], 2, u64::from(u32::MAX) - 2, 4096),
        Err(GraphicsError::DeviceLost)
    );
    assert_eq!(validate_batch(&[fenced; 2], 2, 40, 24), Ok(42));
    assert_eq!(
        validate_batch(&[fenced], 1, 40, 23),
        Err(GraphicsError::Capacity)
    );
}

#[test]
fn cpu_rate_requires_sustained_headroom_and_respects_the_cap() {
    let mut rate = gen_graphics::pacing::CpuMotionRate::default();
    for _ in 0..2 {
        rate.record(4_000);
        assert_eq!(rate.hz(120), 60);
    }
    rate.record(5_000);
    assert_eq!(rate.hz(120), 60);
    for _ in 0..3 {
        rate.record(3_900);
    }
    rate.record(5_500);
    assert_eq!(rate.hz(120), 120);
    assert_eq!(rate.hz(90), 90);
    assert_eq!(rate.hz(60), 60);
    assert_eq!(rate.hz(30), 30);
    rate.record(7_000);
    assert_eq!(rate.hz(120), 60);
}

#[test]
fn cpu_deadlines_include_render_time_and_yield_after_heavy_frames() {
    let mut rate = gen_graphics::pacing::CpuMotionRate::default();
    assert_eq!(rate.next_frame_us(1_000, 6_000, 120), 17_667);
    assert_eq!(rate.next_frame_us(1_000, 25_000, 120), 28_000);
    for _ in 0..3 {
        rate.record(2_000);
    }
    assert_eq!(rate.next_frame_us(1_000, 3_000, 120), 9_334);
    assert_eq!(rate.next_frame_us(1_000, 3_000, 30), 34_334);
    assert_eq!(rate.next_frame_us(u64::MAX - 2, u64::MAX, 60), u64::MAX);
}
