use super::*;
pub(super) fn view(
    v: &mut View,
    m: &Model,
    language: Language,
    persistent: bool,
    can_send: bool,
    can_renew: bool,
) {
    v.text_id(
        1001,
        B::new(28, 8, 424, 40),
        language.app("Nouveau message"),
        T::Title,
    );
    v.text_id(
        1002,
        B::new(28, 60, 424, 24),
        language.app("DESTINATAIRE"),
        T::Section,
    );
    v.phone(1, B::new(24, 92, 432, 64), m.draft[0].as_str());
    v.text_id(1003, B::new(28, 172, 424, 24), "MESSAGE", T::Section);
    v.editor(2, B::new(24, 208, 432, 296).stretch(), m.draft[1].as_str());
    if !can_renew {
        v.text_id(
            1004,
            B::new(28, 540, 276, 30).bottom(),
            if persistent {
                language.app("Brouillon sur cet appareil")
            } else {
                language.app("Données temporaires · sans compte")
            },
            T::Muted,
        );
    } else {
        v.action(
            31,
            B::new(28, 530, 48, 48).bottom(),
            Symbol::Plus,
            Tone::Quiet,
            language.app("Nouvelle demande"),
        );
        v.text_id(
            1031,
            B::new(88, 542, 260, 32).bottom(),
            language.app("Nouvelle demande"),
            T::Body,
        );
    }
    if can_send {
        v.action(
            30,
            B::new(368, 524, 72, 72).bottom(),
            Symbol::Send,
            Tone::Accent,
            language.app("Envoyer le message"),
        );
    } else {
        v.symbol_id(
            1005,
            B::new(368, 524, 72, 72).bottom(),
            Symbol::Send,
            Tone::Quiet,
        );
    }
}
