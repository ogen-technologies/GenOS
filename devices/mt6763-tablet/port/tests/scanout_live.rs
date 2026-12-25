//! Video-address latch model: register readback is deliberately NOT active DMA.
use gen_graphics::{FrameToken, submission::FrameLease};
use ogen_t40_port::scanout::{
    stream::{Completion, Stream},
    update::{BASE, Error, FRAME_BYTES, ORIGINAL, Register, Registers},
};
#[path = "support/display_model.rs"]
mod display_model;
#[path = "support/scanout_bus.rs"]
mod scanout_bus;

struct Video {
    control: scanout_bus::Bus,
    active: [u32; 2],
    fail_at: Option<usize>,
}
impl Default for Video {
    fn default() -> Self {
        Self {
            control: scanout_bus::Bus::default(),
            active: ORIGINAL,
            fail_at: None,
        }
    }
}
impl Registers for Video {
    fn read(&mut self, r: Register) -> Result<u32, Error> {
        self.control.read(r)
    }
    fn write(&mut self, r: Register, v: u32) -> Result<(), Error> {
        if matches!(r, Register::Layer0 | Register::Layer3) && self.control.enable == 1 {
            assert!(r.writable(v));
            self.control.writes.push((r, v));
            self.control.addresses[usize::from(r == Register::Layer3)] = v;
            if self.fail_at == Some(self.control.writes.len()) {
                return Err(Error::Transport);
            }
            // Actual reads keep the old frame until the following SOF.
            Ok(())
        } else {
            self.control.write(r, v)
        }
    }
}
fn lease(output: usize, sequence: u64, epoch: u64) -> FrameLease {
    FrameLease {
        output,
        token: FrameToken {
            generation: 1,
            sequence,
            epoch,
        },
    }
}
fn owner() -> (Stream, Video) {
    let mut stream =
        Stream::new_live(display_model::topology(None, None).unwrap(), 100, 1).unwrap();
    let mut video = Video::default();
    stream.adopt(&mut video).unwrap();
    (stream, video)
}

#[test]
fn rendering_completion_cannot_change_scanout_before_a_fresh_frame_boundary() {
    let (mut stream, mut video) = owner();
    let old = video.active;
    let writes = video.control.writes.len();
    stream.submit(&mut video, lease(2, 1, 0), 10).unwrap();
    assert_eq!(
        video.control.writes.len(),
        writes,
        "GPU completion is not a display boundary; keep the entire old image"
    );
    assert_eq!(video.control.addresses, old);
    for (raw, at) in [(2, 9), (2, 10), (0, 11), (1, 12)] {
        assert_eq!(stream.frame(&mut video, raw, at), Ok(None));
        assert_eq!(video.control.writes.len(), writes);
    }
    assert!(frame(&mut stream, &mut video, 13).is_none());
    assert_eq!(video.control.addresses, [BASE + 2 * FRAME_BYTES; 2]);
    assert_eq!(stream.writable_mask(), 0);
    assert!(frame(&mut stream, &mut video, 14).is_none());
    assert_eq!(stream.writable_mask(), 0);
    assert!(matches!(
        frame(&mut stream, &mut video, 15),
        Some(Completion::Accepted { .. })
    ));
}
fn frame(s: &mut Stream, b: &mut Video, t: u64) -> Option<Completion> {
    // Current frame ends, then all programmed addresses latch at the next SOF.
    let result = s.frame(b, 2, t).unwrap();
    b.active = b.control.addresses;
    result
}
#[test]
fn thousand_live_flips_keep_video_enabled_and_retain_old_dma_until_two_fresh_eofs() {
    let (mut s, mut b) = owner();
    for sequence in 1..=1000 {
        let output = s.writable_mask().trailing_zeros() as usize;
        let token = lease(output, sequence, 0);
        let t = sequence * 10;
        let old = b.active;
        let writes = b.control.writes.len();
        s.submit(&mut b, token, t).unwrap();
        assert_eq!(b.control.writes.len(), writes);
        assert_eq!(
            b.active, old,
            "submission does not change the current reader"
        );
        assert_eq!(
            s.frame(&mut b, 2, t),
            Ok(None),
            "pre-publication event must be ignored"
        );
        assert!(frame(&mut s, &mut b, t + 1).is_none());
        assert_eq!(
            b.control.writes[writes..],
            [
                (Register::Layer0, BASE + output as u32 * FRAME_BYTES),
                (Register::Layer3, BASE + output as u32 * FRAME_BYTES)
            ]
        );
        assert_eq!(s.writable_mask(), 0);
        assert!(frame(&mut s, &mut b, t + 2).is_none());
        assert_eq!(s.writable_mask(), 0, "one EOF cannot free a predecessor");
        let Some(Completion::Accepted { lease, receipt }) = frame(&mut s, &mut b, t + 3) else {
            panic!()
        };
        assert_eq!(lease, token);
        assert_eq!(receipt.frames, 2);
        assert_eq!(receipt.idle_samples, 0);
        assert_eq!(b.control.enable, 1);
        assert_eq!(b.active, [BASE + output as u32 * FRAME_BYTES; 2]);
        assert_eq!(s.writable_mask() & (1 << output), 0);
    }
}
#[test]
fn partial_or_uncertain_address_write_quarantines_every_output_until_real_stop() {
    for fail in [1, 2] {
        let (mut s, mut b) = owner();
        b.fail_at = Some(fail);
        s.submit(&mut b, lease(2, 1, 0), 10).unwrap();
        assert_eq!(s.frame(&mut b, 2, 11), Err(Error::Transport));
        assert_eq!(s.writable_mask(), 0);
        assert!(s.faulted());
        assert_eq!(s.frame(&mut b, 2, 12), Ok(None));
        b.fail_at = None;
        s.stop(&mut b, 13).unwrap();
        b.control.running = false;
        b.control.flow = scanout_bus::IDLE;
        assert_eq!(s.poll(&mut b, 14), Ok(None));
        assert_eq!(s.poll(&mut b, 15), Ok(Some(Completion::Stopped)));
        assert_eq!(b.control.enable, 0);
        assert_eq!(s.writable_mask(), 7);
    }
}

#[test]
fn late_boundary_cannot_extend_the_original_deadline_or_retire_the_old_reader() {
    let (mut stream, mut video) = owner();
    stream.submit(&mut video, lease(2, 1, 0), 10).unwrap();
    assert!(frame(&mut stream, &mut video, 108).is_none());
    assert!(frame(&mut stream, &mut video, 109).is_none());
    assert_eq!(stream.frame(&mut video, 2, 110), Err(Error::Timeout));
    assert_eq!(stream.writable_mask(), 0);
    assert!(stream.faulted());

    let (mut stream, mut video) = owner();
    stream.submit(&mut video, lease(2, 1, 0), 10).unwrap();
    assert_eq!(stream.frame(&mut video, 2, 110), Err(Error::Timeout));
    assert!(video.control.writes.is_empty(), "late EOF cannot publish");
}

#[test]
fn revocation_before_publication_never_exposes_the_abandoned_frame() {
    let (mut stream, mut video) = owner();
    stream.submit(&mut video, lease(2, 1, 0), 10).unwrap();
    stream.invalidate(&mut video, 1, 11).unwrap();
    assert_eq!(stream.frame(&mut video, 2, 12), Ok(None));
    assert_eq!(video.control.addresses, ORIGINAL);
    assert!(
        video
            .control
            .writes
            .iter()
            .all(|(r, _)| !matches!(r, Register::Layer0 | Register::Layer3))
    );
    assert_eq!(stream.writable_mask(), 0);
    video.control.running = false;
    video.control.flow = scanout_bus::IDLE;
    assert_eq!(stream.poll(&mut video, 13), Ok(None));
    assert_eq!(stream.poll(&mut video, 14), Ok(Some(Completion::Stopped)));
}
#[test]
fn missing_irq_timeout_or_frame_fault_never_releases_a_reader() {
    let (mut s, mut b) = owner();
    s.submit(&mut b, lease(2, 1, 0), 10).unwrap();
    assert_eq!(s.poll(&mut b, 110), Err(Error::Timeout));
    assert_eq!(s.writable_mask(), 0);
    let (mut s, mut b) = owner();
    s.submit(&mut b, lease(2, 1, 0), 10).unwrap();
    assert_eq!(s.frame(&mut b, 6, 11), Err(Error::Frame));
    assert_eq!(s.writable_mask(), 0);
}
#[test]
fn duplicate_irq_and_foreign_register_values_cannot_complete_a_live_flip() {
    let (mut s, mut b) = owner();
    s.submit(&mut b, lease(2, 1, 0), 10).unwrap();
    assert_eq!(s.frame(&mut b, 2, 11), Ok(None));
    assert_eq!(s.frame(&mut b, 2, 11), Ok(None));
    assert_eq!(s.writable_mask(), 0);
    b.control.addresses[1] = ORIGINAL[1];
    assert_eq!(s.frame(&mut b, 2, 12), Err(Error::Readback));
    assert_eq!(s.writable_mask(), 0);
}
#[test]
fn revocation_keeps_the_existing_stop_idle_and_erase_boundary() {
    let (mut s, mut b) = owner();
    s.submit(&mut b, lease(2, 1, 0), 10).unwrap();
    s.invalidate(&mut b, 1, 11).unwrap();
    assert_eq!(s.writable_mask(), 0);
    assert_eq!(b.control.enable, 0);
    assert_eq!(s.frame(&mut b, 2, 12), Ok(None));
    b.control.running = false;
    b.control.flow = scanout_bus::IDLE;
    assert_eq!(s.poll(&mut b, 13), Ok(None));
    assert_eq!(s.poll(&mut b, 14), Ok(Some(Completion::Stopped)));
    let writes = b.control.writes.len();
    s.submit(&mut b, lease(0, 2, 0), 15).unwrap_err();
    assert_eq!(b.control.writes.len(), writes);
    s.submit(&mut b, lease(0, 2, 1), 15).unwrap();
    assert_eq!(
        s.writable_mask(),
        0,
        "new epoch still needs the stopped publication path"
    );
}

#[test]
fn renderable_mask_excludes_both_readers_without_authorizing_another_switch() {
    let (mut stream, mut video) = owner();
    stream.submit(&mut video, lease(2, 1, 0), 10).unwrap();
    assert_eq!(
        stream.renderable_mask(),
        0,
        "both inherited readers still live"
    );
    for t in 11..=13 {
        frame(&mut stream, &mut video, t);
    }
    assert_eq!(stream.renderable_mask(), 3);
    stream.submit(&mut video, lease(0, 2, 0), 20).unwrap();
    for t in 20..=22 {
        if t > 20 {
            frame(&mut stream, &mut video, t);
        }
        assert_eq!(stream.renderable_mask(), 2, "only output 1 has no reader");
        assert_eq!(
            stream.writable_mask(),
            0,
            "address transactions stay serialized"
        );
        let writes = video.control.writes.len();
        assert_eq!(
            stream.submit(&mut video, lease(1, 3, 0), t),
            Err(Error::Ownership)
        );
        assert_eq!(video.control.writes.len(), writes);
    }
    stream.invalidate(&mut video, 1, 23).unwrap();
    assert_eq!(
        stream.renderable_mask(),
        0,
        "stop/erasure owns every output"
    );
}
