use gen_hal::KeyCode;
use gen_hal::input::keyboard::translate;
use gen_system::locale::KeyboardLayout::{Azerty, Qwerty};
#[test]
fn physical_layout_modifiers_and_navigation_are_separate() {
    assert_eq!(
        translate(16, 0, Azerty).and_then(KeyCode::character),
        Some('a')
    );
    assert_eq!(
        translate(16, 0, Qwerty).and_then(KeyCode::character),
        Some('q')
    );
    assert_eq!(
        translate(16, 1, Qwerty).and_then(KeyCode::character),
        Some('Q')
    );
    assert_eq!(
        translate(16, 5, Qwerty).and_then(KeyCode::character),
        Some('q')
    );
    assert_eq!(
        translate(2, 0, Azerty).and_then(KeyCode::character),
        Some('&')
    );
    assert_eq!(
        translate(2, 1, Azerty).and_then(KeyCode::character),
        Some('1')
    );
    assert_eq!(
        translate(11, 8, Azerty).and_then(KeyCode::character),
        Some('@')
    );
    assert_eq!(translate(28, 0, Azerty), Some(KeyCode::Enter));
    assert_eq!(translate(103, 0, Qwerty), Some(KeyCode::Up));
    assert_eq!(translate(255, 0, Qwerty), None);
}
#[test]
fn altgr_takes_priority_over_letters_on_the_french_keyboard() {
    assert_eq!(
        translate(18, 8, Azerty).and_then(KeyCode::character),
        Some('€')
    );
    assert_eq!(
        translate(18, 0, Azerty).and_then(KeyCode::character),
        Some('e')
    );
}
