use super::*;
pub(super) fn view(v: &mut View, m: &Model, language: Language, account: bool) {
    v.text_id(
        1001,
        B::new(28, 8, 424, 40),
        language.app("Note personnelle"),
        T::Title,
    );
    v.symbol_id(1002, B::new(28, 60, 20, 20), Symbol::Lock, Tone::Quiet);
    v.text_id(
        1003,
        B::new(60, 56, 360, 28),
        if account {
            language.app("Note courte · sauvegarde automatique")
        } else {
            language.app("Données temporaires · sans compte")
        },
        T::Caption,
    );
    v.editor(1, B::new(24, 108, 432, 420).stretch(), m.draft[0].as_str());
    v.symbol_id(
        1004,
        B::new(28, 558, 24, 24).bottom(),
        Symbol::Note,
        Tone::Accent,
    );
    v.text_id(
        1005,
        B::new(64, 556, 352, 32).bottom(),
        if m.draft[0].is_empty() {
            language.app("Une idée à garder")
        } else if account {
            language.app("Conservée sur cet appareil")
        } else {
            language.app("Données temporaires · sans compte")
        },
        T::Muted,
    );
}
