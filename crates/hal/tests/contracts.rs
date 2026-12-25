use gen_hal::*;
#[test]
fn rejects_overflow_overlap_and_user_mapping_collision() {
    const DEVICES: &[Region] = &[Region::new(0x8000000, 0x200000)];
    const BAD_DEVICES: &[Region] = &[Region::new(0x40200000, 0x200000)];
    let valid = MemoryMap {
        ram: Region::new(0x40000000, 0x8000000),
        kernel: Region::new(0x40200000, 0xe00000),
        dma: Region::new(0x44000000, 0x200000),
        auxiliary_dma: &[],
        devices: DEVICES,
    };
    let user = Region::new(0x50000000, 0x200000);
    assert!(valid.validate(user).is_ok());
    assert!(
        MemoryMap {
            dma: valid.kernel,
            ..valid
        }
        .validate(user)
        .is_err()
    );
    assert!(
        MemoryMap {
            kernel: Region::new(usize::MAX - 1, 0x200000),
            ..valid
        }
        .validate(user)
        .is_err()
    );
    assert!(valid.validate(valid.kernel).is_err());
    assert!(
        MemoryMap {
            devices: BAD_DEVICES,
            ..valid
        }
        .validate(user)
        .is_err()
    );
}
#[test]
fn scaled_display_preserves_aspect_padding_and_guards() {
    let mut pixels = [0xdeadbeef; 18];
    let mut surface = Surface::new(&mut pixels, 4, 3, 5).unwrap();
    surface
        .blit(&[0xff0000, 0x00ff00, 0x0000ff, 0xffffff], 2, 2)
        .unwrap();
    assert_eq!(
        &pixels[..15],
        &[
            0xff0000, 0x808000, 0x00ff00, 0, 0xdeadbeef, 0x800080, 0x808080, 0x80ff80, 0,
            0xdeadbeef, 0x0000ff, 0x8080ff, 0xffffff, 0, 0xdeadbeef,
        ]
    );
    assert_eq!(&pixels[15..], &[0xdeadbeef; 3]);
}
#[test]
fn malformed_surfaces_never_index_memory() {
    let mut pixels = [0; 16];
    assert!(Surface::new(&mut pixels, 8, 8, 8).is_err());
    assert!(Surface::new(&mut pixels, 1, 2, usize::MAX).is_err());
    assert!(Surface::new(&mut pixels, 0, 1, 1).is_err());
    let mut surface = Surface::new(&mut pixels, 4, 4, 4).unwrap();
    assert!(surface.blit(&[], 4, 4).is_err());
}
