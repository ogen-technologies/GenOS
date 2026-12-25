use gen_desktop::{search, text::TextBuffer};

#[test]
fn edits_insert_and_delete_complete_utf8_characters_at_the_caret() {
    let mut text = TextBuffer::<64>::new();
    for ch in "café".chars() {
        assert!(text.insert(ch));
    }
    assert_eq!(text.cursor(), 5);
    text.move_cursor(-1);
    assert_eq!(text.cursor(), 3);
    text.insert('è');
    assert_eq!(text.as_str(), "cafèé");
    text.delete_backward();
    assert_eq!(text.as_str(), "café");
    assert!(!text.set_cursor(4));
    assert_eq!(text.cursor(), 3);
    text.move_cursor(i32::MIN);
    text.delete_backward();
    assert_eq!(text.as_str(), "café");
    text.insert('É');
    assert_eq!(text.as_str(), "Écafé");
    text.move_cursor(i32::MAX);
    assert_eq!(text.cursor(), text.as_str().len());
}
#[test]
fn overflow_and_control_characters_leave_the_buffer_and_caret_unchanged() {
    let mut text = TextBuffer::<4>::new();
    text.push('é');
    text.push('è');
    text.move_cursor(-1);
    let before = text;
    for ch in ['x', '€', '\n', '\0', '\u{202e}', '\u{2066}', '\u{200b}'] {
        assert!(!text.insert(ch));
        assert_eq!(text, before);
    }
    assert!(!text.set_cursor(usize::MAX));
    assert_eq!(text, before);
    text.delete_backward();
    assert_eq!(text.as_str(), "è");
    text.insert('€'); // Three bytes cannot fit alongside the two-byte suffix.
    assert_eq!(text.as_str(), "è");
    text.clear();
    assert_eq!(text, TextBuffer::new());
}
#[test]
fn uppercase_french_accents_find_the_same_local_applications() {
    assert!(search::matches("Paramètres", "PARAMÈTRES"));
    assert!(search::matches("Téléphone", "TÉLÉ"));
    assert!(search::matches("À côté", "Â CÔTÊ"));
}
