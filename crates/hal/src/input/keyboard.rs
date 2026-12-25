use crate::KeyCode;
use gen_system::locale::KeyboardLayout;
/// Consume one Linux EV_KEY modifier event. Both VirtIO transports use
/// this mapping. Caps Lock toggles only on a fresh press, never on repeat.
pub fn modifier(modifiers: &mut u8, code: u16, value: u32) -> bool {
    let mask = match code {
        42 => 1,
        54 => 2,
        58 => 4,
        100 => 8,
        29 => 16,
        97 => 32,
        56 => 64,
        _ => return false,
    };
    if code == 58 {
        if value == 1 {
            *modifiers ^= mask
        }
    } else if value == 0 {
        *modifiers &= !mask;
    } else if value == 1 {
        *modifiers |= mask;
    }
    true
}
pub fn translate(code: u16, modifiers: u8, layout: KeyboardLayout) -> Option<KeyCode> {
    let shift = modifiers & 3 != 0;
    let caps = modifiers & 4 != 0;
    let altgr = modifiers & 8 != 0;
    let fixed = match code {
        1 => Some(KeyCode::Escape),
        14 => Some(KeyCode::Backspace),
        15 => Some(KeyCode::Tab),
        28 => Some(KeyCode::Enter),
        57 => Some(KeyCode::Space),
        103 => Some(KeyCode::Up),
        105 => Some(KeyCode::Left),
        106 => Some(KeyCode::Right),
        108 => Some(KeyCode::Down),
        _ => None,
    };
    if fixed.is_some() {
        return fixed;
    }
    let french = layout == KeyboardLayout::Azerty;
    let letter = match code {
        16..=25 => {
            Some(if french { b"azertyuiop" } else { b"qwertyuiop" }[(code - 16) as usize] as char)
        }
        30..=38 => {
            Some(if french { b"qsdfghjkl" } else { b"asdfghjkl" }[(code - 30) as usize] as char)
        }
        44..=49 => Some(if french { b"wxcvbn" } else { b"zxcvbn" }[(code - 44) as usize] as char),
        39 if french => Some('m'),
        50 if !french => Some('m'),
        _ => None,
    };
    let c = if altgr && french {
        match code {
            3 => '~',
            4 => '#',
            5 => '{',
            6 => '[',
            7 => '|',
            8 => '`',
            9 => '\\',
            10 => '^',
            11 => '@',
            12 => ']',
            13 => '}',
            18 => '€',
            _ => return None,
        }
    } else if let Some(c) = letter {
        if shift ^ caps {
            c.to_ascii_uppercase()
        } else {
            c
        }
    } else if (2..=11).contains(&code) {
        let index = usize::from(code - 2);
        if french {
            if shift || caps {
                b"1234567890"[index] as char
            } else {
                "&é\"'(-è_çà".chars().nth(index)?
            }
        } else if shift {
            b"!@#$%^&*()"[index] as char
        } else {
            b"1234567890"[index] as char
        }
    } else {
        let (plain, upper) = if french {
            match code {
                12 => (')', '°'),
                13 => ('=', '+'),
                26 => ('^', '¨'),
                27 => ('$', '£'),
                40 => ('ù', '%'),
                41 => ('²', '²'),
                43 => ('*', 'µ'),
                50 => (',', '?'),
                51 => (';', '.'),
                52 => (':', '/'),
                53 => ('!', '§'),
                86 => ('<', '>'),
                _ => return None,
            }
        } else {
            match code {
                12 => ('-', '_'),
                13 => ('=', '+'),
                26 => ('[', '{'),
                27 => (']', '}'),
                39 => (';', ':'),
                40 => ('\'', '"'),
                41 => ('`', '~'),
                43 => ('\\', '|'),
                51 => (',', '<'),
                52 => ('.', '>'),
                53 => ('/', '?'),
                _ => return None,
            }
        };
        if shift { upper } else { plain }
    };
    Some(match c {
        '1' => KeyCode::One,
        '2' => KeyCode::Two,
        '3' => KeyCode::Three,
        'd' => KeyCode::D,
        'x' => KeyCode::X,
        't' => KeyCode::T,
        'p' => KeyCode::P,
        'r' => KeyCode::R,
        'h' => KeyCode::H,
        'c' => KeyCode::C,
        'j' => KeyCode::J,
        _ => KeyCode::Character(c),
    })
}

#[cfg(test)]
mod modifier_tests {
    use super::*;
    #[test]
    fn both_sides_survive_release_and_caps_does_not_repeat() {
        let mut m = 0;
        for code in [29, 97, 56, 42, 54, 100, 58] {
            assert!(modifier(&mut m, code, 1))
        }
        assert_eq!(m, 127);
        for code in [29, 42, 56, 100, 58] {
            assert!(modifier(&mut m, code, 0))
        }
        assert!(modifier(&mut m, 58, 2));
        assert_eq!(m, 32 | 2 | 4);
        assert!(!modifier(&mut m, 20, 1));
        assert_eq!(
            translate(20, m, KeyboardLayout::Azerty)
                .unwrap()
                .character(),
            Some('t')
        );
    }
}
