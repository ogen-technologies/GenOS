use gen_hal::{SystemButton, input::PowerButton};
#[test]
fn short_coalesced_and_held_presses_are_one_shot_and_never_become_a_second_short_press() {
    let mut key = PowerButton::default();
    assert_eq!(key.sample(false, 0), None);
    assert_eq!(key.sample(true, 10), None);
    assert_eq!(key.sample(true, 20), None);
    assert_eq!(key.sample(false, 100), Some(SystemButton::Power));
    assert_eq!(key.sample(true, 200), None);
    assert_eq!(key.sample(false, 200), Some(SystemButton::Power));
    key.sample(true, 300);
    assert_eq!(key.poll(999), None);
    assert_eq!(key.poll(1000), Some(SystemButton::PowerMenu));
    assert_eq!(key.poll(1500), None);
    assert_eq!(key.sample(false, 1600), None);
    key.sample(true, 2000);
    assert_eq!(key.sample(false, 3000), Some(SystemButton::PowerMenu));
    key.sample(true, 4000);
    key.cancel();
    assert_eq!(key.poll(8000), None);
    assert_eq!(key.sample(false, 9000), None);
}
