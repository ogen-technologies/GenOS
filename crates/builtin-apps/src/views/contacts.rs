use super::*;
pub(super) fn view(v: &mut View, m: &Model, language: Language, can_save: bool) {
    v.back_navigation(m.mode != 0);
    if m.mode == 2 {
        v.surface_id(1001, B::new(24, 92, 432, 344), Surface::Glass);
        v.symbol_id(1002, B::new(208, 132, 64, 64), Symbol::Trash, Tone::Danger);
        v.text_id(
            1003,
            B::new(48, 220, 384, 60),
            language.app("Supprimer ce contact ?"),
            T::BodyCenter,
        );
        v.text_id(
            1004,
            B::new(48, 286, 384, 48),
            m.draft[0].as_str(),
            T::BodyCenter,
        );
        v.action(
            35,
            B::new(212, 350, 56, 56),
            Symbol::Trash,
            Tone::Danger,
            language.app("Confirmer la suppression"),
        );
    } else if m.mode == 1 {
        v.text_id(
            1005,
            B::new(24, 18, 432, 36),
            if m.selected.is_some() {
                language.app("Modifier le contact")
            } else {
                language.app("Nouveau contact")
            },
            T::Title,
        );
        v.surface_id(1006, B::new(24, 84, 432, 304), Surface::Glass);
        v.text_id(
            1007,
            B::new(44, 108, 392, 24),
            language.app("NOM"),
            T::Section,
        );
        v.input(1, B::new(40, 144, 400, 64), m.draft[0].as_str());
        v.text_id(
            1008,
            B::new(44, 240, 392, 24),
            language.app("TÉLÉPHONE"),
            T::Section,
        );
        v.phone(2, B::new(40, 276, 400, 64), m.draft[1].as_str());
        if can_save {
            v.action(
                30,
                B::new(204, 436, 72, 72).bottom(),
                Symbol::Check,
                Tone::Accent,
                language.app("Enregistrer le contact"),
            );
        } else {
            v.symbol_id(
                1009,
                B::new(204, 436, 72, 72).bottom(),
                Symbol::Lock,
                Tone::Quiet,
            );
        }
        v.text_id(
            1020,
            B::new(48, 520, 384, 48).bottom(),
            if can_save {
                language.app("Enregistrer")
            } else {
                language.choose(
                    "Stockage privé indisponible · profil temporaire",
                    "Private storage unavailable · temporary profile",
                )
            },
            T::CaptionCenter,
        );
        if m.selected.is_some() {
            v.action(
                32,
                B::new(368, 448, 48, 48).bottom(),
                Symbol::Trash,
                Tone::Danger,
                language.app("Supprimer le contact"),
            );
        }
    } else {
        v.text_id(
            1010,
            B::new(28, 12, 332, 40),
            language.app("Votre carnet"),
            T::Title,
        );
        v.action(
            31,
            B::new(392, 8, 56, 56),
            if contact_draft(m) {
                Symbol::Arrow
            } else {
                Symbol::Plus
            },
            Tone::Accent,
            language.app(if contact_draft(m) {
                "Reprendre le brouillon"
            } else {
                "Nouveau contact"
            }),
        );
        let mut row = 0;
        let mut order = core::array::from_fn::<_, 8, _>(|i| i);
        order.sort_unstable_by(|&a, &b| {
            m.contacts[a][0]
                .as_str()
                .chars()
                .flat_map(char::to_lowercase)
                .cmp(
                    m.contacts[b][0]
                        .as_str()
                        .chars()
                        .flat_map(char::to_lowercase),
                )
                .then_with(|| a.cmp(&b))
        });
        for i in order {
            let entry = &m.contacts[i];
            if entry[0].is_empty() {
                continue;
            }
            let y = 88 + row * 60;
            v.row(
                40 + i as u16,
                B::new(24, y, 432, 56),
                Symbol::Person,
                entry[0].as_str(),
            );
            row += 1;
        }
        if row == 0 {
            v.surface_id(1011, B::new(24, 108, 432, 288), Surface::Glass);
            v.symbol_id(1012, B::new(204, 152, 72, 72), Symbol::Person, Tone::Accent);
            v.text_id(
                1013,
                B::new(48, 264, 384, 36),
                language.app("Aucun contact"),
                T::BodyCenter,
            );
            v.text_id(
                1014,
                B::new(48, 312, 384, 28),
                if can_save {
                    language.app("Votre carnet reste sur cet appareil")
                } else {
                    language.choose(
                        "Stockage privé indisponible · profil temporaire",
                        "Private storage unavailable · temporary profile",
                    )
                },
                T::CaptionCenter,
            );
        }
        v.symbol_id(
            1015,
            B::new(28, 576, 20, 20).bottom(),
            Symbol::Lock,
            Tone::Quiet,
        );
        v.text_id(
            1016,
            B::new(60, 574, 360, 28).bottom(),
            language.app("Contacts personnels"),
            T::Muted,
        );
    }
}
