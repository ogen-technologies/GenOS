use gen_boot::{Region, fdt::Fdt};
use ogen_t40_port::{
    Error,
    boot::{EntryState, Resources},
    handoff::Framebuffer,
    memory::Inventory,
    scanout::Scanout,
    uart,
};
use std::collections::BTreeMap;

#[derive(Default)]
struct Node {
    properties: Vec<(String, Vec<u8>)>,
    children: BTreeMap<String, Node>,
}

fn word(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend(value.to_be_bytes());
}
fn align(bytes: &mut Vec<u8>) {
    while !bytes.len().is_multiple_of(4) {
        bytes.push(0);
    }
}
fn pairs(values: &[(u64, u64)]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|&(start, size)| start.to_be_bytes().into_iter().chain(size.to_be_bytes()))
        .collect()
}

fn encode(properties: &[(&str, &str, Vec<u8>)], reservations: &[(u64, u64)]) -> Vec<u8> {
    let mut root = Node::default();
    for (path, key, value) in properties {
        let mut node = &mut root;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            node = node.children.entry(part.into()).or_default();
        }
        node.properties.push(((*key).into(), value.clone()));
    }
    fn emit(node: &Node, name: &str, structure: &mut Vec<u8>, strings: &mut Vec<u8>) {
        word(structure, 1);
        structure.extend(name.bytes());
        structure.push(0);
        align(structure);
        for (key, value) in &node.properties {
            word(structure, 3);
            word(structure, value.len() as u32);
            word(structure, strings.len() as u32);
            strings.extend(key.bytes());
            strings.push(0);
            structure.extend(value);
            align(structure);
        }
        for (name, child) in &node.children {
            emit(child, name, structure, strings);
        }
        word(structure, 2);
    }
    let mut structure = Vec::new();
    let mut strings = Vec::new();
    emit(&root, "", &mut structure, &mut strings);
    word(&mut structure, 9);
    let map = pairs(reservations);
    let start = 56 + map.len();
    let mut bytes = Vec::new();
    for value in [
        0xd00dfeed,
        (start + structure.len() + strings.len()) as u32,
        start as u32,
        (start + structure.len()) as u32,
        40,
        17,
        16,
        0,
        strings.len() as u32,
        structure.len() as u32,
    ] {
        word(&mut bytes, value);
    }
    bytes.extend(map);
    bytes.extend([0; 16]);
    bytes.extend(structure);
    bytes.extend(strings);
    bytes
}

fn base() -> Vec<(&'static str, &'static str, Vec<u8>)> {
    vec![
        ("/", "compatible", b"mediatek,mt6763\0".to_vec()),
        ("/", "#address-cells", 2u32.to_be_bytes().to_vec()),
        ("/", "#size-cells", 2u32.to_be_bytes().to_vec()),
        ("/memory", "device_type", b"memory\0".to_vec()),
        ("/memory", "reg", pairs(&[(0x40000000, 0xc0000000)])),
        ("/psci", "method", b"smc\0".to_vec()),
        (
            "/apuart0@11002000",
            "compatible",
            b"mediatek,mt6735-uart\0".to_vec(),
        ),
        (
            "/apuart0@11002000",
            "reg",
            pairs(&[(0x11002000, 0x1000), (0x11000600, 0x80), (0x11000680, 0x80)]),
        ),
        (
            "/interrupt-controller@40001000",
            "compatible",
            b"arm,gic-v3\0".to_vec(),
        ),
        (
            "/interrupt-controller@40001000",
            "reg",
            pairs(&[
                (0xc000000, 0x40000),
                (0xc100000, 0x200000),
                (0xc530620, 0x1000),
                (0xc530690, 0x1000),
            ]),
        ),
        (
            "/reserved-memory",
            "#address-cells",
            2u32.to_be_bytes().to_vec(),
        ),
        (
            "/reserved-memory",
            "#size-cells",
            2u32.to_be_bytes().to_vec(),
        ),
        ("/reserved-memory", "ranges", vec![]),
    ]
}

#[test]
fn watchdog_mmio_requires_the_exact_board_node_and_full_register_extent() {
    use ogen_t40_port::watchdog;
    let mut properties = base();
    properties.extend([
        (
            "/toprgu@10007000",
            "compatible",
            b"mediatek,mt6763-toprgu\0".to_vec(),
        ),
        ("/toprgu@10007000", "reg", pairs(&[(0x10007000, 4096)])),
    ]);
    let bytes = encode(&properties, &[]);
    assert_eq!(
        watchdog::resource(&Fdt::new(&bytes).unwrap()).unwrap(),
        Region::new(0x10007000, 4096).unwrap()
    );
    for wrong in [
        pairs(&[(0x10007000, 0x2000)]),
        pairs(&[(0x10008000, 4096)]),
        vec![],
    ] {
        let mut changed = properties.clone();
        changed.last_mut().unwrap().2 = wrong;
        let bytes = encode(&changed, &[]);
        assert_eq!(
            watchdog::resource(&Fdt::new(&bytes).unwrap()),
            Err(watchdog::Error::Identity)
        );
    }
    let bytes = encode(&base(), &[]);
    assert_eq!(
        watchdog::resource(&Fdt::new(&bytes).unwrap()),
        Err(watchdog::Error::Identity)
    );
}

#[test]
fn timer_frequency_requires_the_exact_ppi_layout_and_clock_before_any_driver_access() {
    use ogen_t40_port::interrupts;
    let mut properties = base();
    let irqs = [1u32, 13, 8, 1, 14, 8, 1, 11, 8, 1, 10, 8]
        .into_iter()
        .flat_map(u32::to_be_bytes)
        .collect();
    properties.extend([
        ("/timer", "compatible", b"arm,armv8-timer\0".to_vec()),
        ("/timer", "interrupts", irqs),
        (
            "/timer",
            "clock-frequency",
            13_000_000u32.to_be_bytes().to_vec(),
        ),
    ]);
    let bytes = encode(&properties, &[]);
    assert_eq!(
        interrupts::timer_frequency(&Fdt::new(&bytes).unwrap()),
        Ok(13_000_000)
    );
    properties.last_mut().unwrap().2 = 12_000_000u32.to_be_bytes().to_vec();
    let bytes = encode(&properties, &[]);
    assert!(interrupts::timer_frequency(&Fdt::new(&bytes).unwrap()).is_err());
}

#[test]
fn board_identity_and_mmio_are_exact_not_inferred_from_node_names() {
    let bytes = encode(&base(), &[]);
    let resources = Resources::inspect(&Fdt::new(&bytes).unwrap()).unwrap();
    assert_eq!(resources.gic_distributor.start, 0xc000000);
    for (path, key, value) in [
        ("/", "compatible", b"other,board\0".to_vec()),
        ("/psci", "method", b"hvc\0".to_vec()),
        ("/memory", "reg", pairs(&[(0x40000000, 0x300000000)])),
        (
            "/apuart0@11002000",
            "reg",
            pairs(&[(0x9000000, 0x1000), (0x11000600, 0x80), (0x11000680, 0x80)]),
        ),
    ] {
        let mut properties = base();
        properties
            .iter_mut()
            .find(|(p, k, _)| *p == path && *k == key)
            .unwrap()
            .2 = value;
        let bytes = encode(&properties, &[]);
        assert!(Resources::inspect(&Fdt::new(&bytes).unwrap()).is_err());
    }
}

#[test]
fn entry_requires_supported_el_disabled_translation_and_bounded_dtb() {
    let bytes = encode(&base(), &[]);
    let resources = Resources::inspect(&Fdt::new(&bytes).unwrap()).unwrap();
    let good = EntryState {
        exception_level: 1,
        sctlr: 0x1000,
        dtb: Region::new(0x54000000, 0x40000).unwrap(),
        timer_hz: 13_000_000,
    };
    assert!(good.validate(&resources).is_ok());
    assert!(
        EntryState {
            exception_level: 2,
            ..good
        }
        .validate(&resources)
        .is_ok()
    );
    for bad in [
        EntryState {
            exception_level: 3,
            ..good
        },
        EntryState { sctlr: 1, ..good },
        EntryState { sctlr: 4, ..good },
        EntryState {
            timer_hz: 0,
            ..good
        },
        EntryState {
            dtb: Region::new(0x54000001, 0x1000).unwrap(),
            ..good
        },
        EntryState {
            dtb: Region::new(0xfffff000, 0x2000).unwrap(),
            ..good
        },
    ] {
        assert!(bad.validate(&resources).is_err());
    }
}

#[test]
fn unknown_firmware_nodes_and_header_reservations_cannot_be_allocated() {
    let mut properties = base();
    properties.push((
        "/reserved-memory/new-firmware",
        "reg",
        pairs(&[(0x48000000, 0x2000), (0x49000000, 0x1000)]),
    ));
    let bytes = encode(&properties, &[(0x47000000, 0x1000)]);
    let inventory = Inventory::inspect(&bytes).unwrap();
    assert_eq!(inventory.reservations().count(), 3);
    for address in [0x47000000, 0x48000000, 0x49000000] {
        assert_eq!(
            inventory.check_claims(&[Region::new(address, 0x1000).unwrap()]),
            Err(Error::Conflict)
        );
    }
    assert!(
        inventory
            .check_claims(&[Region::new(0x50000000, 0x200000).unwrap()])
            .is_ok()
    );
    assert_eq!(
        inventory.check_claims(&[
            Region::new(0x50000000, 0x200000).unwrap(),
            Region::new(0x50100000, 0x1000).unwrap()
        ]),
        Err(Error::Conflict)
    );
    assert_eq!(
        inventory.check_claims(&[Region::new(0x50000001, 0x1000).unwrap()]),
        Err(Error::Bounds)
    );
}

#[test]
fn dynamic_windows_never_become_fake_owned_ram_and_disabled_static_is_reserved() {
    let mut properties = base();
    properties.extend([
        (
            "/reserved-memory/dynamic",
            "size",
            4096u64.to_be_bytes().to_vec(),
        ),
        (
            "/reserved-memory/dynamic",
            "alloc-ranges",
            pairs(&[(0x40000000, 0x80000000)]),
        ),
        (
            "/reserved-memory/inactive",
            "size",
            4096u64.to_be_bytes().to_vec(),
        ),
        (
            "/reserved-memory/inactive",
            "status",
            b"disabled\0".to_vec(),
        ),
        (
            "/reserved-memory/static",
            "reg",
            pairs(&[(0x48000000, 4096)]),
        ),
        ("/reserved-memory/static", "status", b"disabled\0".to_vec()),
    ]);
    let bytes = encode(&properties, &[]);
    let inventory = Inventory::inspect(&bytes).unwrap();
    assert_eq!(inventory.unresolved(), 1);
    assert_eq!(inventory.reservations().count(), 2);
    assert_eq!(
        inventory.check_claims(&[Region::new(0x50000000, 4096).unwrap()]),
        Err(Error::UnresolvedReservations)
    );
    assert_eq!(
        inventory.check_claims(&[Region::new(0x48000000, 4096).unwrap()]),
        Err(Error::Conflict)
    );
}

#[test]
fn malformed_reservations_fail_closed_without_panics() {
    let mut properties = base();
    properties.push(("/reserved-memory/test", "reg", pairs(&[(0x48000000, 4096)])));
    let bytes = encode(&properties, &[]);
    for n in 0..bytes.len() {
        assert!(Inventory::inspect(&bytes[..n]).is_err());
    }
    properties.push(("/reserved-memory/test", "reg", pairs(&[(0x49000000, 4096)])));
    assert!(Inventory::inspect(&encode(&properties, &[])).is_err());
    properties.pop();
    properties.push((
        "/reserved-memory/test/nested",
        "reg",
        pairs(&[(0x49000000, 4096)]),
    ));
    assert!(Inventory::inspect(&encode(&properties, &[])).is_err());
    assert!(Inventory::inspect(&encode(&base(), &[(u64::MAX, 4096)])).is_err());
    let reservations: Vec<_> = (0..65).map(|n| (0x60000000 + n * 4096, 4096)).collect();
    assert!(matches!(
        Inventory::inspect(&encode(&base(), &reservations)),
        Err(Error::Limit)
    ));
}

#[test]
fn rounding_scanout_to_large_mmu_blocks_must_not_expose_firmware_neighbors() {
    let framebuffer = Region::new(0x7f140000, 0xdb0000).unwrap();
    let mut properties = base();
    properties.extend([
        (
            "/reserved-memory/scanout",
            "reg",
            pairs(&[(framebuffer.start, framebuffer.size)]),
        ),
        (
            "/reserved-memory/spm",
            "reg",
            pairs(&[(0x7fef0000, 0x10000)]),
        ),
        (
            "/reserved-memory/sspm",
            "reg",
            pairs(&[(0x7ff00000, 0xc0000)]),
        ),
    ]);
    let bytes = encode(&properties, &[]);
    let inventory = Inventory::inspect(&bytes).unwrap();
    assert_eq!(
        inventory.check_owned_mapping(framebuffer, 0x200000),
        Err(Error::Conflict)
    );
    assert_eq!(
        inventory.check_owned_mapping(framebuffer, 4096),
        Ok(framebuffer)
    );
    assert_eq!(
        inventory.check_owned_mapping(framebuffer, 0),
        Err(Error::Bounds)
    );
    assert_eq!(
        inventory.check_owned_mapping(Region::new(0x50000000, 4096).unwrap(), 4096),
        Err(Error::Bounds)
    );
}

#[test]
fn retained_scanout_does_not_grant_unknown_dynamic_ram_or_round_into_neighbors() {
    let framebuffer = Region::new(0x7f140000, 0xdb0000).unwrap();
    let mut properties = base();
    properties.extend([
        (
            "/reserved-memory/scanout",
            "reg",
            pairs(&[(framebuffer.start, framebuffer.size)]),
        ),
        (
            "/reserved-memory/spm",
            "reg",
            pairs(&[(0x7fef0000, 0x10000)]),
        ),
        (
            "/reserved-memory/dynamic",
            "size",
            0x100000u64.to_be_bytes().to_vec(),
        ),
        (
            "/reserved-memory/dynamic",
            "alloc-ranges",
            pairs(&[(0x40000000, 0xc0000000)]),
        ),
        (
            "/reserved-memory/unaligned",
            "reg",
            pairs(&[(0x60000001, 8191)]),
        ),
    ]);
    let bytes = encode(&properties, &[]);
    let inventory = Inventory::inspect(&bytes).unwrap();
    assert_eq!(inventory.unresolved(), 1);
    assert_eq!(
        inventory.check_retained_mapping(framebuffer),
        Ok(framebuffer)
    );
    assert_eq!(
        inventory.check_owned_mapping(framebuffer, 4096),
        Err(Error::UnresolvedReservations)
    );
    assert_eq!(
        inventory.check_owned_mapping(framebuffer, 0x200000),
        Err(Error::Conflict)
    );
    for unowned in [
        Region::new(framebuffer.start, framebuffer.size + 4096).unwrap(),
        Region::new(framebuffer.start, 4096).unwrap(),
        Region::new(0x50000000, 4096).unwrap(),
        Region::new(0x60000001, 8191).unwrap(),
    ] {
        assert_eq!(
            inventory.check_retained_mapping(unowned),
            Err(Error::Bounds)
        );
    }
    assert_eq!(
        inventory.check_claims(&[Region::new(0x50000000, 4096).unwrap()]),
        Err(Error::UnresolvedReservations)
    );
    properties.push((
        "/reserved-memory/conflict",
        "reg",
        pairs(&[(framebuffer.start + 4096, 4096)]),
    ));
    let bytes = encode(&properties, &[]);
    assert_eq!(
        Inventory::inspect(&bytes)
            .unwrap()
            .check_retained_mapping(framebuffer),
        Err(Error::Conflict)
    );
}

fn framebuffer() -> Framebuffer {
    Framebuffer {
        address: 0x7f140000,
        reserved_bytes: 0xdb0000,
        width: 800,
        height: 1280,
        stride: 800,
        buffers: 3,
    }
}

#[test]
fn scanout_clips_to_visible_pixels_and_never_exposes_padding_or_firmware_tail() {
    let scanout = Scanout::from_handoff(framebuffer()).unwrap();
    let last = scanout.row(2, 1279, 799, usize::MAX).unwrap();
    assert_eq!(last.pixel_offset, 3 * 800 * 1280 - 1);
    assert_eq!(last.pixel_count, 1);
    for (buffer, y, x, width) in [(3, 0, 0, 1), (0, 1280, 0, 1), (0, 0, 800, 1), (0, 0, 0, 0)] {
        assert!(scanout.row(buffer, y, x, width).is_none());
    }
    let padded = Scanout::from_handoff(Framebuffer {
        stride: 804,
        ..framebuffer()
    })
    .unwrap();
    assert_eq!(padded.row(0, 1, 790, 50).unwrap().pixel_offset, 1594);
    assert_eq!(padded.row(0, 1, 790, 50).unwrap().pixel_count, 10);
    for bad in [
        Framebuffer {
            stride: 799,
            ..framebuffer()
        },
        Framebuffer {
            buffers: 4,
            ..framebuffer()
        },
        Framebuffer {
            reserved_bytes: 4096,
            ..framebuffer()
        },
        Framebuffer {
            height: usize::MAX,
            ..framebuffer()
        },
    ] {
        assert!(Scanout::from_handoff(bad).is_err());
    }
}

#[derive(Default)]
struct Uart {
    line: u32,
    busy: u32,
    polls: u32,
    writes: Vec<(u16, u32)>,
    broken: bool,
}
impl uart::Registers for Uart {
    fn read(&mut self, offset: u16) -> Result<u32, uart::Error> {
        if self.broken {
            return Err(uart::Error::Transport);
        }
        match offset {
            0x0c => Ok(self.line),
            0x14 => {
                self.polls += 1;
                Ok(if self.polls > self.busy { 0x20 } else { 0 })
            }
            _ => panic!("unexpected register"),
        }
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), uart::Error> {
        self.writes.push((offset, value));
        Ok(())
    }
}

#[test]
fn uart_preserves_configuration_and_waits_only_within_its_budget() {
    let mut io = Uart {
        line: 3,
        busy: 2,
        ..Default::default()
    };
    uart::transmit(&mut io, b'A', 3).unwrap();
    assert_eq!(io.polls, 3);
    assert_eq!(io.writes, [(0, 65)]);
    let mut io = Uart {
        line: 3,
        busy: u32::MAX,
        ..Default::default()
    };
    assert_eq!(uart::transmit(&mut io, b'A', 4), Err(uart::Error::Timeout));
    assert_eq!(io.polls, 4);
    assert!(io.writes.is_empty());
    for line in [0x83, 0] {
        let mut io = Uart {
            line,
            ..Default::default()
        };
        assert_eq!(
            uart::transmit(&mut io, b'A', 4),
            Err(uart::Error::Configuration)
        );
        assert_eq!(io.polls, 0);
        assert!(io.writes.is_empty());
    }
    let mut io = Uart {
        broken: true,
        ..Default::default()
    };
    assert_eq!(
        uart::transmit(&mut io, b'A', 4),
        Err(uart::Error::Transport)
    );
    assert_eq!(uart::transmit(&mut io, b'A', 0), Err(uart::Error::Budget));
}
