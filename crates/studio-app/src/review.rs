//! Installation consent uses only facts from the host's exact package review.
use super::*;
use gen_app_contract::Resource;
use gen_uix::{Bounds as B, TextStyle as T, View};
impl Editor {
    pub(crate) fn review_rows(&self) -> usize {
        usize::from((self.viewport.height - 180) / 44).clamp(1, 8)
    }
    pub(crate) fn review_fact_count(&self) -> usize {
        10 + self
            .review_info
            .map_or(0, |info| {
                Resource::ALL
                    .into_iter()
                    .filter(|resource| info.permissions.contains(*resource))
                    .count()
            })
            .max(1)
    }
    pub(crate) fn draw_review(&self, view: &mut View<'_>) -> Result<()> {
        let info = self.review_info.ok_or(Error::Invalid)?;
        view.back_navigation(true);
        let width = self.viewport.width - 24;
        view.text(
            B::new(12, 8, width, 36),
            "Vérifier l’installation",
            T::Section,
        );
        view.text(
            B::new(12, 44, width, 36),
            if info.trusted_publisher {
                "Éditeur déjà autorisé sur ce profil"
            } else {
                "Nouvel éditeur · votre autorisation est requise"
            },
            T::Muted,
        );
        for (row, index) in (self.review_offset..self.review_fact_count())
            .take(self.review_rows())
            .enumerate()
        {
            let mut label = labels::Label::new();
            match index {
                0 => label.format(format_args!("Application : {}", info.label.as_str())),
                1 => label.format(format_args!("Identifiant : {}", info.bundle.as_str())),
                2 => label.format(format_args!(
                    "Version : {} · révision {}",
                    info.version, info.artifact.revision
                )),
                3 => label.format(format_args!("Empreinte de l’éditeur :")),
                4 => label.hex(&info.publisher[..16]),
                5 => label.hex(&info.publisher[16..]),
                6 => label.format(format_args!("Empreinte du paquet :")),
                7 => label.hex(&info.artifact.digest[..16]),
                8 => label.hex(&info.artifact.digest[16..]),
                9 => label.format(format_args!("Accès demandés par cette version :")),
                resource => {
                    if let Some(resource) = Resource::ALL
                        .into_iter()
                        .filter(|resource| info.permissions.contains(*resource))
                        .nth(resource - 10)
                    {
                        label.format(format_args!("{}", resource.label()));
                    } else {
                        label.format(format_args!("Aucun accès supplémentaire"));
                    }
                }
            }
            view.text(
                B::new(12, 84 + row as u16 * 44, width, 40),
                label.text(),
                T::Body,
            );
        }
        let y = self.viewport.height - 92;
        if self.review_offset > 0 {
            view.button(30, B::new(12, y, 112, 44), "Précédent");
        }
        if self.review_offset + self.review_rows() < self.review_fact_count() {
            view.button(31, B::new(self.viewport.width - 124, y, 112, 44), "Suivant");
        } else if self.pending.is_none() {
            view.button(
                37,
                B::new(12, y, width, 44),
                if info.trusted_publisher {
                    "Installer cette version"
                } else {
                    "Autoriser cet éditeur et installer"
                },
            );
        }
        view.text(
            B::new(12, self.viewport.height - 40, width, 32),
            if self.pending.is_some() {
                "Installation en cours…"
            } else {
                "Aucun accès n’est accordé avant confirmation."
            },
            T::Status,
        );
        Ok(())
    }
}
