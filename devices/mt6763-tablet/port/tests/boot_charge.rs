use ogen_t40_port::boot::charge_only_tag;

#[test]
fn firmware_charge_mode_is_explicit_and_bounded() {
    let mut tag = [0u8; 16];
    tag[..4].copy_from_slice(&3u32.to_le_bytes());
    tag[4..8].copy_from_slice(&0x4100_0802u32.to_le_bytes());
    tag[12..].copy_from_slice(&1u32.to_le_bytes());
    for mode in 0u32..=100 {
        tag[8..12].copy_from_slice(&mode.to_le_bytes());
        for n in [12, 16] {
            match mode {
                0 => assert_eq!(charge_only_tag(&tag[..n]), Ok(false)),
                8 | 9 => assert_eq!(charge_only_tag(&tag[..n]), Ok(true)),
                _ => assert!(charge_only_tag(&tag[..n]).is_err()),
            }
        }
    }
    tag[8..12].copy_from_slice(&8u32.to_le_bytes());
    for n in 0..16 {
        if n != 12 {
            assert!(charge_only_tag(&tag[..n]).is_err());
        }
    }
    let mut excess = tag.to_vec();
    excess.push(0);
    assert!(charge_only_tag(&excess).is_err());
    for i in 0..8 {
        let mut corrupt = tag;
        corrupt[i] ^= 1;
        assert!(charge_only_tag(&corrupt).is_err());
    }
}
