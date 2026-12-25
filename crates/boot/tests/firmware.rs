use gen_boot::{Error, Region, fdt::Fdt};

#[path = "../../../devices/mt6763-tablet/handoff.rs"]
mod handoff;

fn tree(properties: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut structure = Vec::new();
    let mut strings = Vec::new();
    let word = |out: &mut Vec<u8>, n: u32| out.extend_from_slice(&n.to_be_bytes());
    let begin = |out: &mut Vec<u8>, name: &str| {
        word(out, 1);
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
    };
    begin(&mut structure, "");
    for &(path, key, value) in properties {
        let parts: Vec<_> = path.split('/').filter(|s| !s.is_empty()).collect();
        for part in &parts {
            begin(&mut structure, part);
        }
        word(&mut structure, 3);
        word(&mut structure, value.len() as u32);
        word(&mut structure, strings.len() as u32);
        strings.extend_from_slice(key.as_bytes());
        strings.push(0);
        structure.extend_from_slice(value);
        while !structure.len().is_multiple_of(4) {
            structure.push(0);
        }
        for _ in parts {
            word(&mut structure, 2);
        }
    }
    word(&mut structure, 2);
    word(&mut structure, 9);
    let total = 56 + structure.len() + strings.len();
    let mut out = Vec::new();
    for value in [
        0xd00dfeed,
        total as u32,
        56,
        (56 + structure.len()) as u32,
        40,
        17,
        16,
        0,
        strings.len() as u32,
        structure.len() as u32,
    ] {
        word(&mut out, value);
    }
    out.extend_from_slice(&[0; 16]);
    out.extend(structure);
    out.extend(strings);
    out
}

#[test]
fn paths_and_duplicates_never_silently_select_an_address() {
    let bytes = tree(&[
        ("/chosen", "value", b"first"),
        ("/other", "value", b"second"),
    ]);
    let fdt = Fdt::new(&bytes).unwrap();
    assert_eq!(fdt.required("/chosen", "value"), Ok(&b"first"[..]));
    assert_eq!(fdt.property("/missing", "value"), Ok(None));
    let bytes = tree(&[
        ("/chosen", "value", b"first"),
        ("/chosen", "value", b"second"),
    ]);
    assert_eq!(
        Fdt::new(&bytes).unwrap().required("/chosen", "value"),
        Err(Error::Conflict)
    );
}

#[test]
fn every_truncation_is_rejected_without_panic() {
    let bytes = tree(&[("/chosen", "value", b"content")]);
    for length in 0..bytes.len() {
        assert!(Fdt::new(&bytes[..length]).is_err());
    }
    for offset in (0..40).step_by(4) {
        let mut invalid = bytes.clone();
        invalid[offset..offset + 4].fill(0xff);
        // boot_cpuid_phys is informational and may be any u32.
        if offset != 28 {
            assert!(Fdt::new(&invalid).is_err());
        }
    }
}

#[test]
fn region_overflow_is_not_a_memory_reservation() {
    assert!(Region::new(u64::MAX, 1).is_err());
    assert!(Region::new(1, 0).is_err());
    assert!(!Region::new(0, 4096).unwrap().contains(Region {
        start: u64::MAX,
        size: 2
    }));
}

#[test]
fn trace_console_requires_its_exact_firmware_reservation() {
    let two = 2u32.to_be_bytes();
    for (address, length, compatible, accepted) in [
        (0x5441_0000u64, 0xe0000u64, &b"mediatek,pstore\0"[..], true),
        (0x5442_0000, 0xe0000, &b"mediatek,pstore\0"[..], false),
        (0x5441_0000, 0x8000, &b"mediatek,pstore\0"[..], false),
        (0x5441_0000, 0xe0000, &b"other\0"[..], false),
    ] {
        let mut region = Vec::new();
        region.extend_from_slice(&address.to_be_bytes());
        region.extend_from_slice(&length.to_be_bytes());
        let path = "/reserved-memory/pstore-reserved-memory@54410000";
        let bytes = tree(&[
            ("/reserved-memory", "#address-cells", &two),
            ("/reserved-memory", "#size-cells", &two),
            ("/reserved-memory", "ranges", b""),
            (path, "reg", &region),
            (path, "compatible", compatible),
        ]);
        let result = handoff::trace_console(&Fdt::new(&bytes).unwrap());
        assert_eq!(result.is_ok(), accepted);
        if accepted {
            assert_eq!(result.unwrap(), Region::new(0x5449_f000, 0x40000).unwrap());
        }
    }
}

#[test]
fn packed_mtk_tag_is_checked_against_reserved_memory_not_stale_extras() {
    let two = 2u32.to_be_bytes();
    let mut reserved = Vec::new();
    reserved.extend_from_slice(&0x7f140000u64.to_be_bytes());
    reserved.extend_from_slice(&0xdb0000u64.to_be_bytes());
    let mut tag = Vec::new();
    tag.extend_from_slice(&0x7f140000u64.to_le_bytes());
    tag.extend_from_slice(&1u32.to_le_bytes());
    tag.extend_from_slice(&6000u32.to_le_bytes());
    tag.extend_from_slice(&0xdb0000u32.to_le_bytes());
    tag.extend_from_slice(b"jd9365da_h3_hd_dsi_vdo_boe_n91\0");
    let build = |tag: &[u8]| {
        tree(&[
            ("/", "#address-cells", &two),
            ("/", "#size-cells", &two),
            ("/reserved-memory", "#address-cells", &two),
            ("/reserved-memory", "#size-cells", &two),
            ("/reserved-memory", "ranges", b""),
            ("/reserved-memory/mblock-5-framebuffer", "reg", &reserved),
            ("/chosen", "atag,videolfb", tag),
            (
                "/chosen",
                "atag,videolfb-fb_base_l",
                &0x5e605000u32.to_be_bytes(),
            ),
        ])
    };
    let bytes = build(&tag);
    let framebuffer = handoff::framebuffer(&Fdt::new(&bytes).unwrap()).unwrap();
    assert_eq!(framebuffer.address, 0x7f140000);
    assert_eq!((framebuffer.width, framebuffer.height), (800, 1280));
    tag[0] = 1;
    assert_eq!(
        handoff::framebuffer(&Fdt::new(&build(&tag)).unwrap()),
        Err(Error::Conflict)
    );
}
