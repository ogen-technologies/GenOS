use super::*;
pub(super) fn view(v: &mut View, language: Language, _account: bool) {
    v.text_id(
        1001,
        B::new(28, 8, 424, 40),
        language.app("Votre position"),
        T::Title,
    );
    v.surface_id(1002, B::new(24, 72, 432, 260), Surface::Glass);
    v.symbol_id(
        1003,
        B::new(196, 108, 88, 88),
        Symbol::Compass,
        Tone::Accent,
    );
    v.text_id(
        1004,
        B::new(48, 232, 384, 36),
        language.app("Aucune position disponible"),
        T::BodyCenter,
    );
    v.text_id(
        1005,
        B::new(48, 282, 384, 28),
        language.app("Localisation à votre demande"),
        T::CaptionCenter,
    );
    v.text_id(
        1006,
        B::new(28, 366, 424, 24),
        language.app("PRÉCISION"),
        T::Section,
    );
    v.row(
        30,
        B::new(24, 406, 432, 72),
        Symbol::Locate,
        language.app("Position approximative"),
    );
    v.row(
        31,
        B::new(24, 492, 432, 72),
        Symbol::Locate,
        language.app("Position précise"),
    );
}
