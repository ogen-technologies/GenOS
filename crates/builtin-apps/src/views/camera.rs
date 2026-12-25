use super::*;
pub(super) fn view(v: &mut View, m: &Model, language: Language, _account: bool) {
    v.surface_id(1001, B::new(24, 12, 432, 456).stretch(), Surface::Inset);
    v.text_id(
        1002,
        B::new(44, 36, 392, 28),
        if m.mode == 0 {
            language.app("CAMÉRA ARRIÈRE")
        } else {
            language.app("CAMÉRA AVANT")
        },
        T::Section,
    );
    v.symbol_id(1003, B::new(200, 164, 80, 80), Symbol::Camera, Tone::Quiet);
    v.text_id(
        1004,
        B::new(48, 280, 384, 36),
        language.app("Aucun aperçu disponible"),
        T::BodyCenter,
    );
    v.text_id(
        1005,
        B::new(48, 330, 384, 44),
        language.app("La caméra nécessite un pilote actif"),
        T::CaptionCenter,
    );
    v.text_id(
        1006,
        B::new(184, 482, 112, 24).bottom(),
        "PHOTO",
        T::CaptionCenter,
    );
    v.action(
        30,
        B::new(200, 516, 80, 80).bottom(),
        Symbol::Camera,
        Tone::Accent,
        language.app("Prendre une photo"),
    );
    v.action(
        31,
        B::new(368, 532, 56, 56).bottom(),
        Symbol::SwitchCamera,
        Tone::Quiet,
        language.app("Changer de caméra"),
    );
}
