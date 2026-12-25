use ogen_t40_port::entropy::{Error, Health, STARTUP_BLOCKS};

fn fixture(index: u32) -> [u32; 4] {
    [
        0xaaaa_aaaa ^ index,
        0x5555_5555 ^ index.rotate_left(5),
        0xdead_beef ^ index.rotate_left(11),
        0x1234_5678 ^ index.rotate_left(19),
    ]
}
#[test]
fn deterministic_fixture_can_pass_health_but_is_not_claimed_to_be_entropy() {
    let mut gate = Health::new();
    for i in 0..STARTUP_BLOCKS {
        assert!(!gate.report().ready);
        gate.push(fixture(i as u32)).unwrap();
    }
    let result = gate.report();
    assert!(result.ready);
    assert_eq!(result.samples, 32);
    assert!((1024..=3072).contains(&result.ones));
}
#[test]
fn stuck_repeated_and_cycling_sources_latch_failure_permanently() {
    for block in [[0; 4], [u32::MAX; 4]] {
        let mut gate = Health::new();
        assert_eq!(gate.push(block), Err(Error::Stuck));
        assert_eq!(gate.push(fixture(0)), Err(Error::Latched));
    }
    let mut gate = Health::new();
    gate.push(fixture(0)).unwrap();
    gate.push(fixture(1)).unwrap();
    assert_eq!(gate.push(fixture(0)), Err(Error::Repeated));
    assert!(!gate.report().ready);
}
#[test]
fn changing_but_extremely_biased_output_is_rejected_at_the_first_complete_window() {
    let mut gate = Health::new();
    for i in 1..32 {
        gate.push([i, 0, 0, 0]).unwrap();
    }
    assert_eq!(gate.push([32, 0, 0, 0]), Err(Error::StuckLane));
    assert!(!gate.report().ready);
}

#[test]
fn balanced_partial_abi_results_cannot_masquerade_as_four_random_words() {
    let mut gate = Health::new();
    for i in 0..31 {
        gate.push([0xaaaa_aaaa ^ i, 0x7472_6e67, 0x5555_5555, 0xaaaa_aaaa])
            .unwrap();
    }
    assert_eq!(
        gate.push([0xaaaa_aaaa ^ 31, 0x7472_6e67, 0x5555_5555, 0xaaaa_aaaa]),
        Err(Error::StuckLane)
    );
}

#[test]
fn varied_but_biased_full_words_do_not_pass_the_window_check() {
    let mut gate = Health::new();
    for i in 1..32 {
        gate.push([i, i + 1, i + 2, i + 3]).unwrap();
    }
    assert_eq!(gate.push([32, 33, 34, 35]), Err(Error::Distribution));
}
