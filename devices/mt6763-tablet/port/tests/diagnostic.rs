use ogen_t40_port::diagnostic::{CAPACITY, CONSOLE_BYTES, Log};

#[test]
fn retained_updates_match_full_snapshots_with_constant_write_work() {
    let mut log = Log::new();
    let mut retained = vec![0xa5; CONSOLE_BYTES + 16];
    let mut old_bytes = 0usize;
    let mut new_bytes = 0usize;
    // Growing history, interleaved state replacement, and full-log last-slot
    // replacement all use the same retained encoding consumed by Recovery.
    for i in 0..2000u64 {
        let stage = if i % 3 == 0 { 0x31 } else { 0x1000 + i as u32 };
        let patch = log.record_update(stage, i, !i);
        assert_eq!(patch.body().len(), 78);
        assert_eq!(patch.header().len(), 8);
        assert!(patch.offset() >= 12);
        assert!(patch.offset() + patch.body().len() <= CONSOLE_BYTES);
        retained[..4].fill(0); // A partial commit is never a valid old report.
        retained[patch.offset()..patch.offset() + patch.body().len()].copy_from_slice(patch.body());
        retained[4..12].copy_from_slice(patch.header());
        assert_eq!(&retained[..4], &[0; 4]);
        retained[..4].copy_from_slice(&gen_boot::trace::SIGNATURE.to_le_bytes());
        let expected = log.encode();
        assert_eq!(&retained[..expected.bytes().len()], expected.bytes());
        assert_eq!(&retained[CONSOLE_BYTES..], &[0xa5; 16]);
        old_bytes += expected.bytes().len() + 4;
        new_bytes += patch.body().len() + patch.header().len() + 8;
    }
    assert!(old_bytes > new_bytes * 100);
    // A new session may leave public bytes beyond the declared length. They
    // must not become part of that session's report or reappear after reset.
    let mut fresh = Log::new();
    let patch = fresh.record_update(1, 123, 456);
    retained[..4].fill(0);
    retained[patch.offset()..patch.offset() + patch.body().len()].copy_from_slice(patch.body());
    retained[4..12].copy_from_slice(patch.header());
    retained[..4].copy_from_slice(&gen_boot::trace::SIGNATURE.to_le_bytes());
    let expected = fresh.encode();
    assert_eq!(&retained[..expected.bytes().len()], expected.bytes());
    assert_eq!(expected.bytes().len(), 90);
}

fn lines(log: &Log) -> Vec<String> {
    let encoded = log.encode();
    let bytes = encoded.bytes();
    let length = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    assert_eq!(bytes[..4], gen_boot::trace::SIGNATURE.to_le_bytes());
    assert_eq!(bytes[4..8], bytes[8..12]);
    assert_eq!(length + 12, bytes.len());
    assert!(bytes.len() <= CONSOLE_BYTES);
    String::from_utf8(bytes[12..].to_vec())
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn fatal_report_is_fresh_numeric_and_cannot_contain_old_log_or_panic_text() {
    let session = *b"0123456789abcdef";
    let mut live = Log::new();
    live.record(0x490, 4, 660);
    live.record(0x494, 15, 4);
    let at = gen_hal::Fault::panic_at("private-path-is-not-exported.rs", 47, 13);
    let data = lines(&Log::fatal(session, at));
    assert_eq!(data.len(), 2);
    assert!(data[0].contains("stage=00000001 a=3736353433323130 b=6665646362613938"));
    assert!(data[1].contains("stage=000000e3"));
    assert!(data[1].contains("b=0000002f0000000d"));
    for line in &data {
        assert!(!line.contains("private-path"));
        assert!(!line.contains("stage=00000490"));
        assert!(!line.contains("stage=00000494"));
    }
    assert_eq!(lines(&live).len(), 2);
    let data = lines(&Log::fatal(
        session,
        gen_hal::Fault::Exception {
            syndrome: 0x96000040,
            pc: 0x40200000,
            address: 0x42200000,
        },
    ));
    assert_eq!(data.len(), 3);
    assert!(data[1].contains("stage=000000e1 a=0000000096000040 b=0000000040200000"));
    assert!(data[2].contains("stage=000000e2 a=0000000042200000 b=0000000000000000"));
}

#[test]
fn full_system_windows_and_terminal_errors_fit_after_the_observed_boot_footprint() {
    let mut log = Log::new();
    // Public stage IDs from the actual closure07 footprint, including repeated
    // storage and cover events. No dependency on a mutable local hardware file.
    let prefix = [
        0x1, 0x4d0, 0x8a, 0x8b, 0x8c, 0x90, 0x4e0, 0x4f0, 0x96, 0x396, 0x397, 0x398, 0x399, 0x39a,
        0x1d0, 0x1d1, 0x1d2, 0x1d3, 0x1d4, 0x1d5, 0x1d6, 0x1d7, 0x1d8, 0x1d9, 0x1da, 0x1db, 0x1dc,
        0x1e0, 0x1e1, 0x1e2, 0x1e3, 0x1e4, 0x1e5, 0x1e6, 0x1e7, 0x1e8, 0x1e9, 0x1ef, 0x91, 0x105,
        0x100, 0x110, 0x111, 0x112, 0x113, 0x114, 0x101, 0xb1, 0xb4, 0xb0, 0xb8, 0xb9, 0xba, 0xbb,
        0xa5, 0xa0, 0xa1, 0xb2, 0xa8, 0xbc, 0xd0, 0xd1, 0xd2, 0xd3, 0xd4, 0xa2, 0xaa, 0xab, 0xa4,
        0xa6, 0x93, 0x370, 0x1c2, 0x92, 0x94, 0x31, 0x140, 0x141, 0x142, 0x143, 0x144, 0x145,
        0x146, 0x147, 0x147, 0x148, 0x147, 0x148, 0x140, 0x149, 0x14a, 0x14b, 0x1c0, 0x1a1, 0x1a0,
        0x49a, 0x371, 0x95, 0x103, 0x491, 0x49b, 0x492, 0x49c, 0xa3, 0x493, 0x49c, 0x4f2, 0x49c,
        0x4f6, 0x49c, 0x4f6, 0x498, 0x4c0, 0x4c1, 0x4c2, 0x4c3, 0x495, 0x496, 0x4d3, 0x4d4, 0x497,
        0x4c8, 0x4c9, 0x4ca, 0x4cb, 0x4cc, 0x4cd, 0x4e2, 0x4e3, 0x4e4, 0x490, 0x4f1, 0x4f3, 0x494,
    ];
    for tag in prefix {
        log.record(tag, 1, 0);
    }
    assert_eq!(lines(&log).len(), 134);
    for i in 0..4 {
        for j in 0..6 {
            log.record(0x4a0 + i * 8 + j, 2, 3);
        }
    }
    for tag in [
        0x4e0, 0x4e0, 0x4f6, 0x4f6, 0x4d1, 0x49d, 0x4d2, 0x482, 0x483, 0x4fe, 0x485, 0x486,
    ] {
        log.record(tag, 4, 5);
    }
    let data = lines(&log);
    assert_eq!(data.len(), 170);
    assert!(data.len() < CAPACITY);
    assert_eq!(CONSOLE_BYTES, 14988);
    const { assert!(CONSOLE_BYTES <= ogen_lab_protocol::MAX_REPORT) };
    for i in 0..4 {
        for j in 0..6 {
            let tag = 0x4a0 + i * 8 + j;
            assert!(data.iter().any(|s| s.contains(&format!("stage={tag:08x}"))));
        }
    }
    assert!(data.iter().any(|s| s.contains("stage=000004fe")));
}

#[test]
fn cpu_milestones_survive_continuous_animation_updates() {
    let mut log = Log::new();
    assert!(lines(&log).is_empty());
    log.record(0x10, 0x54000000, 8);
    log.record(0x12, 0x30c50830, 13000000);
    for second in 0..1000 {
        log.record(0x31, second, 8);
    }
    log.record(0x41, 585000000, 13000000);
    let data = lines(&log);
    assert_eq!(data.len(), 4);
    assert!(data[0].contains("stage=00000010 a=0000000054000000 b=0000000000000008"));
    assert!(data[1].contains("stage=00000012 a=0000000030c50830"));
    assert!(data[2].contains("stage=00000031 a=00000000000003e7"));
    assert!(data[3].contains("stage=00000041"));
}

#[test]
fn exhaustion_retains_initial_context_and_latest_failure_without_overflow() {
    let mut log = Log::new();
    for stage in 0..1000 {
        log.record(stage, u64::MAX, u64::MAX);
    }
    log.record(0xe1, 0x96000040, 0x40080000);
    let data = lines(&log);
    assert_eq!(data.len(), CAPACITY);
    for (index, line) in data[..CAPACITY - 1].iter().enumerate() {
        assert!(line.contains(&format!("stage={index:08x}")));
    }
    assert!(data[CAPACITY - 1].contains("stage=000000e1 a=0000000096000040 b=0000000040080000"));
}

#[test]
fn interleaved_input_and_animation_preserve_the_whole_dependency_checkpoint() {
    let mut log = Log::new();
    for stage in 0xb0..=0xbb {
        log.record(stage, 1, 0);
    }
    for sample in 0..1000 {
        log.record(0x31, sample, 0);
        log.record(0xa4, sample % 4, 0);
    }
    log.record(0x97, 585000000, 1440);
    let data = lines(&log);
    assert_eq!(data.len(), 15);
    assert!(data.last().unwrap().contains("stage=00000097"));
    assert!(data[12].contains("a=00000000000003e7"));
}
#[test]
fn battery_and_frame_samples_do_not_evict_gpu_memory_and_pixel_receipts() {
    let mut log = Log::new();
    // Boot context, dependency/reset/IRQ, both job receipts and raster v2 geometry.
    for stage in (0x80..0x98)
        .chain(0x1d0..0x1dd)
        .chain(0x1e0..0x1eb)
        .chain(0x210..0x218)
        .chain(0x220..0x223)
        .chain(0x230..0x232)
        .chain(0x240..0x255)
        .chain(0x260..0x268)
        .chain(0x270..0x276)
        .chain(0x280..0x289)
        .chain(0x290..0x29a)
    {
        log.record(stage, 1, 0);
    }
    for sample in 0..1000 {
        for stage in [
            0x31, 0x100, 0x103, 0x1b0, 0x1b2, 0x1b3, 0x1b4, 0x1c0, 0x1c1, 0x1c3, 0x1c4,
        ] {
            log.record(stage, sample, 0);
        }
    }
    log.record(0x97, 585000000, 1440);
    let data = lines(&log);
    assert!(data.len() < CAPACITY);
    for stage in (0x280..0x289).chain(0x290..0x29a) {
        assert!(
            data.iter()
                .any(|line| line.contains(&format!("stage={stage:08x}")))
        );
    }
    assert!(
        data.iter()
            .any(|line| line.contains("stage=000001c1 a=00000000000003e7"))
    );
    assert!(data.last().unwrap().contains("stage=00000097"));
}

#[test]
fn full_card_configuration_and_input_progress_fit_without_losing_reset_evidence() {
    let mut log = Log::new();
    for stage in 0x80..0xb0 {
        log.record(stage, 1, 2);
    }
    for index in 0..32 {
        log.record(0x150 + index, u64::MAX, index.into());
    }
    for stage in (0x140..0x14c).chain(0x170..0x178).chain(0xb0..0xbc) {
        log.record(stage, 1, 2);
    }
    for sample in 0..1000 {
        log.record(0x103, sample, 0);
        log.record(0x31, sample, 0);
    }
    log.record(0x97, 585000000, 1440);
    let data = lines(&log);
    assert!(data.len() < CAPACITY);
    for index in 0..32 {
        assert!(
            data.iter()
                .any(|line| line.contains(&format!("stage={:08x}", 0x150 + index)))
        );
    }
    assert!(data.last().unwrap().contains("stage=00000097"));
    for stage in (0x140..0x14c).chain(0x170..0x178) {
        assert!(
            data.iter()
                .any(|line| line.contains(&format!("stage={stage:08x}")))
        );
    }
}

#[test]
fn isolated_usb_mmu_batch_keeps_all_fault_receipts_and_return_within_existing_budget() {
    let mut log = Log::new();
    // Exact isolated USB boot footprint (no input/UI/storage). Includes repeated
    // return-arm and dependency-capture records, not just unique tag counts.
    let prefix = [1, 0x8a, 0x8b, 0x8c, 0x90, 0x190, 0x190, 0x96, 0x91, 0x1b0];
    for stage in prefix
        .into_iter()
        .chain(0x1d0..0x1dd)
        .chain(0x1e0..0x1ea)
        .chain([0x1ef, 0x93, 0x200, 0x200])
        .chain(0x230..0x232)
        .chain(0x240..0x255)
        .chain(0x260..0x268)
        .chain(0x270..0x276)
        .chain(0x280..0x289)
        .chain(0x2b0..0x2b7)
        .chain(0x2b8..0x2bf)
        .chain(0x2c0..0x2c9)
        .chain(0x2d0..0x2d6)
        .chain(0x210..0x218)
        .chain(0x220..0x223)
    {
        log.record(stage, 1, 0);
    }
    assert_eq!(lines(&log).len(), 123);
    log.record(0x300, 2, 31); // final USB transport counters use a separate tag
    log.record(0x190, 1, 0); // final return-to-Fastboot arm
    assert!(lines(&log).len() < CAPACITY);
    for stage in (0x2b0..0x2b7)
        .chain(0x2b8..0x2bf)
        .chain(0x2c0..0x2c9)
        .chain(0x2d0..0x2d6)
    {
        assert!(
            lines(&log)
                .iter()
                .any(|r| r.contains(&format!("stage={stage:08x}")))
        );
    }
}

#[test]
fn raster_display_batch_preserves_pixels_display_and_recovery_without_growing_the_log() {
    let mut log = Log::new();
    // Footprint recorded by the raster v2 image, plus the bounded display
    // observation and the two final recovery records. No UI/service sampling.
    let prefix = [1, 0x8a, 0x8b, 0x8c, 0x90, 0x190, 0x190, 0x96, 0x91, 0x1b0];
    for stage in prefix
        .into_iter()
        .chain(0x1d0..0x1dd)
        .chain(0x1e0..0x1ea)
        .chain([0x1ef, 0x93, 0x200, 0x200])
        .chain(0x230..0x232)
        .chain(0x240..0x255)
        .chain(0x260..0x268)
        .chain(0x270..0x276)
        .chain(0x2a0..0x2a6)
        .chain(0x2e0..0x2ee)
        .chain([0x2f1, 0x2f2])
        .chain(0x280..0x289)
        .chain(0x210..0x218)
        .chain(0x220..0x223)
    {
        log.record(stage, 1, 0);
    }
    assert_eq!(lines(&log).len(), 116);
    for index in 0..ogen_t40_port::scanout::observation::TRACE_RECORDS {
        log.record(0x310 + index as u32, 1, 0);
    }
    log.record(0x300, 2, 31);
    log.record(0x190, 1, 0);
    let data = lines(&log);
    assert_eq!(data.len(), 127);
    assert!(data.len() < CAPACITY);
    for stage in (0x2e0..0x2ee).chain([0x2f1, 0x2f2]).chain(0x310..0x319) {
        assert!(
            data.iter()
                .any(|line| line.contains(&format!("stage={stage:08x}")))
        );
    }
    assert!(data.last().unwrap().contains("stage=00000190"));
}

#[test]
fn display_path_batch_retains_every_result_without_reusing_rasters_full_trace() {
    let mut log = Log::new();
    let prefix = [1, 0x8a, 0x8b, 0x8c, 0x90, 0x190, 0x190, 0x96, 0x91, 0x1b0];
    for stage in prefix
        .into_iter()
        .chain(0x1d0..0x1dd)
        .chain(0x1e0..0x1ea)
        .chain([0x1ef, 0x93, 0x200, 0x200])
        .chain(0x230..0x232)
        .chain(0x240..0x255)
        .chain(0x260..0x268)
        .chain(0x270..0x276)
        .chain(0x280..0x289)
        .chain(0x290..0x29a)
        .chain(0x210..0x218)
        .chain(0x220..0x223)
    {
        log.record(stage, 1, 0);
    }
    assert_eq!(lines(&log).len(), 104);
    for i in 0..ogen_t40_port::scanout::observation::TRACE_RECORDS {
        log.record(0x310 + i as u32, 1, 0);
    }
    for i in 0..ogen_t40_port::scanout::frame_irq::TRACE_RECORDS {
        log.record(0x320 + i as u32, 1, 0);
    }
    for i in 0..ogen_t40_port::scanout::path::TRACE_RECORDS {
        log.record(0x330 + i as u32, 1, 0);
    }
    for i in 0..ogen_t40_port::scanout::update::TRACE_RECORDS {
        log.record(0x340 + i as u32, 1, 0);
    }
    for i in 0..ogen_t40_port::gpu::scanout_image::TRACE_RECORDS {
        log.record(0x350 + i as u32, 1, 0);
    }
    log.record(0x300, 2, 31);
    log.record(0x190, 1, 0);
    let records = lines(&log);
    assert_eq!(records.len(), 155);
    assert!(records.len() < CAPACITY);
    for tag in (0x310..0x319)
        .chain(0x320..0x328)
        .chain(0x330..0x33c)
        .chain(0x340..0x348)
        .chain(0x350..0x35c)
    {
        assert!(
            records
                .iter()
                .any(|r| r.contains(&format!("stage={tag:08x}")))
        );
    }
}
