use super::*;
pub(super) fn view(v: &mut View, m: &Model, language: Language, can_send: bool, can_renew: bool) {
    v.phone_styled(
        1,
        B::new(24, 0, 432, 56),
        m.draft[1].as_str(),
        gen_uix::PhoneStyle::Display,
    );
    let keys =
        gen_uix::layout::Grid::new(B::new(96, 216, 288, 324).bottom(), [72, 72], [36, 12], 3);
    for (i, digit) in ["1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "0", "#"]
        .into_iter()
        .enumerate()
    {
        v.key(
            10 + i as u16,
            keys.cell(i as u16).expect("fixed keypad fits its viewport"),
            digit,
        );
    }
    v.action(
        24,
        B::new(100, 560, 48, 48).bottom(),
        Symbol::Plus,
        Tone::Quiet,
        language.app("Préfixe international"),
    );
    if can_send {
        v.action(
            23,
            B::new(204, 544, 72, 72).bottom(),
            Symbol::Phone,
            Tone::Accent,
            language.app("Appeler"),
        );
    } else {
        v.symbol_id(
            1023,
            B::new(204, 544, 72, 72).bottom(),
            Symbol::Phone,
            Tone::Quiet,
        );
    }
    if can_renew {
        v.action(
            31,
            B::new(96, 128, 48, 48),
            Symbol::Plus,
            Tone::Quiet,
            language.app("Nouvelle demande"),
        );
        v.text_id(
            1031,
            B::new(156, 140, 240, 32),
            language.app("Nouvelle demande"),
            T::Body,
        );
    }
    v.action(
        22,
        B::new(332, 560, 48, 48).bottom(),
        Symbol::Erase,
        Tone::Quiet,
        language.app("Effacer le dernier chiffre"),
    );
}
