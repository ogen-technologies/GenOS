use gen_boot::Region;
use ogen_t40_port::{
    Error,
    paging::{Access, LIMIT, PAGE, Plan, Table},
};

const BASE: u64 = 0x41000000;
fn region(start: u64, size: u64) -> Region {
    Region::new(start, size).unwrap()
}
fn plan(pages: usize) -> Plan {
    let mut plan = Plan::new();
    plan.map(region(BASE, pages as u64 * PAGE), Access::Data)
        .unwrap();
    plan
}

#[test]
fn exact_framebuffer_mapping_never_covers_neighboring_firmware_or_rounds_down() {
    let mut plan = plan(32);
    plan.exclude(region(0x7fef0000, 0x110000)).unwrap();
    plan.map(region(0x7f140000, 0xdb0000), Access::Framebuffer)
        .unwrap();
    let mut storage = vec![Table::ZERO; 32];
    let tables = plan.build(&mut storage, BASE).unwrap();
    for address in [0x7f140000, 0x7feeffff] {
        let translated = tables.translate(address).unwrap();
        assert_eq!(translated.physical_address, address);
        assert_eq!(translated.attribute_index, 2);
        assert!(!translated.executable && !translated.el0_accessible && !translated.read_only);
    }
    for address in [
        0, 0x7f000000, 0x7f13ffff, 0x7fef0000, 0x7ff00000, 0x7ffc0000, LIMIT,
    ] {
        assert!(tables.translate(address).is_none());
    }
    assert!(tables.used_pages() < 16);
    assert_eq!(core::mem::size_of::<Table>(), PAGE as usize);
    assert_eq!(core::mem::align_of::<Table>(), PAGE as usize);
}

#[test]
fn permissions_have_no_write_execute_combination_or_user_access() {
    let mut plan = plan(32);
    for (address, access) in [
        (0x40200000, Access::Code),
        (0x40300000, Access::ReadOnly),
        (0x40400000, Access::Data),
        (0x11002000, Access::Device),
    ] {
        plan.map(region(address, PAGE), access).unwrap();
    }
    let mut storage = vec![Table::ZERO; 32];
    let tables = plan.build(&mut storage, BASE).unwrap();
    for (address, ro, execute, attribute) in [
        (0x40200000, true, true, 1),
        (0x40300000, true, false, 1),
        (0x40400000, false, false, 1),
        (0x11002000, false, false, 0),
    ] {
        let entry = tables.translate(address + 37).unwrap();
        assert_eq!(
            (entry.read_only, entry.executable, entry.attribute_index),
            (ro, execute, attribute)
        );
        assert_eq!(entry.physical_address, address + 37);
        assert!(!entry.el0_accessible);
    }
}

#[test]
fn independent_tables_span_gigabytes_and_preserve_the_last_page_below_four_gib() {
    let mut plan = plan(16);
    plan.map(region(0x7ffff000, 2 * PAGE), Access::Data)
        .unwrap();
    plan.map(region(LIMIT - PAGE, PAGE), Access::ReadOnly)
        .unwrap();
    let mut storage = vec![Table::ZERO; 16];
    let tables = plan.build(&mut storage, BASE).unwrap();
    for address in [0x7fffffff, 0x80000000, 0x80000fff, LIMIT - 1] {
        assert_eq!(tables.translate(address).unwrap().physical_address, address);
    }
    assert!(tables.translate(0x80001000).is_none());
    assert!(tables.translate(LIMIT).is_none());
}

#[test]
fn guards_and_mapping_conflicts_cannot_silently_replace_an_earlier_request() {
    for first_guard in [false, true] {
        let mut plan = plan(8);
        let area = region(0x40200000, PAGE);
        if first_guard {
            plan.exclude(area).unwrap();
            assert_eq!(plan.map(area, Access::Code), Err(Error::Conflict));
        } else {
            plan.map(area, Access::Code).unwrap();
            assert_eq!(plan.exclude(area), Err(Error::Conflict));
        }
        let mut storage = vec![Table::ZERO; 8];
        assert_eq!(
            plan.build(&mut storage, BASE)
                .unwrap()
                .translate(area.start)
                .is_none(),
            first_guard
        );
    }
}

#[test]
fn failed_build_is_transactional_including_table_exhaustion_and_bad_arena() {
    let mut storage = vec![Table::ZERO; 8];
    plan(8).build(&mut storage, BASE).unwrap();
    let original = storage.clone();
    let mut huge = Plan::new();
    huge.map(region(PAGE, LIMIT - PAGE), Access::Data).unwrap();
    assert!(matches!(huge.build(&mut storage, BASE), Err(Error::Limit)));
    assert!(storage == original);
    assert!(matches!(
        plan(8).build(&mut storage, BASE + 1),
        Err(Error::Bounds)
    ));
    assert!(storage == original);
    let mut executable_arena = Plan::new();
    executable_arena
        .map(region(BASE, 8 * PAGE), Access::Code)
        .unwrap();
    assert!(matches!(
        executable_arena.build(&mut storage, BASE),
        Err(Error::Conflict)
    ));
    assert!(storage == original);
    assert!(matches!(plan(8).build(&mut [], BASE), Err(Error::Limit)));
}

#[test]
fn overflow_unaligned_and_unbounded_requests_are_rejected_before_iteration() {
    for invalid in [
        Region {
            start: u64::MAX,
            size: PAGE,
        },
        Region {
            start: 0x40000000,
            size: 0,
        },
        Region {
            start: 0x40000001,
            size: PAGE,
        },
        region(LIMIT - PAGE, 2 * PAGE),
        region(0, PAGE),
    ] {
        assert!(Plan::new().map(invalid, Access::Data).is_err());
    }
    let mut plan = Plan::new();
    for n in 1..=32 {
        plan.exclude(region(n * PAGE, PAGE)).unwrap();
    }
    assert_eq!(plan.exclude(region(33 * PAGE, PAGE)), Err(Error::Limit));
}
