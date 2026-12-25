//! Bounded metadata-to-row projection. No service work and no retained strings.
use super::*;
use crate::components::Text as Formatted;
use core::fmt::Write;

mod confirmation;
mod devices;
mod enrollment;
mod history;
mod keys;
mod recovery;

impl UiState {
    pub(crate) fn key_portfolio_rows(&self) -> usize {
        self.key_portfolio_rows_for(self.key_portfolio.view)
    }
    pub(crate) fn key_portfolio_rows_for(&self, view: View) -> usize {
        self.portfolio_count_for(view) + usize::from(self.portfolio_visible_error(view).is_some())
    }
    fn portfolio_visible_error(&self, view: View) -> Option<AppError> {
        self.key_portfolio.projection.error.filter(|error| {
            !(*error == AppError::AccountRequired
                && view == View::Form(Form::Begin)
                && self.portfolio_can_begin())
        })
    }
    fn portfolio_count_for(&self, view: View) -> usize {
        use model::Page;
        let p = &self.key_portfolio.projection;
        match (view, &p.page) {
            (View::List, _) if !p.available => 3 + usize::from(self.portfolio_can_begin()),
            (View::List, Page::Keys(page)) => {
                page.items.iter().flatten().count()
                    + 8
                    + usize::from(page.next.is_some())
                    + usize::from(p.pending_mutation && p.error.is_none())
            }
            (View::Key { id, version }, _) => self.portfolio_key(id, version).map_or(1, |key| {
                10 + usize::from(version == 0)
                    + 3 * usize::from(version == 0 && key.state == model::State::Active)
            }),
            (View::Devices, Page::Devices(page)) => {
                page.items.iter().flatten().count().max(1) + 3 + usize::from(page.next.is_some())
            }
            (View::Device(id), _) => {
                if self.portfolio_device(id).is_some() {
                    7
                } else {
                    1
                }
            }
            (View::History, Page::History(page)) => {
                page.items.iter().flatten().count().max(1) + 3 + usize::from(page.next.is_some())
            }
            (View::Audit(_), Page::History(_)) => 9,
            (View::Versions(_), Page::Versions(page)) => {
                page.items.iter().flatten().count().max(1) + 2 + usize::from(page.next.is_some())
            }
            (View::Receivers, Page::Receivers(page)) => {
                page.devices.items.iter().flatten().count().max(1)
                    + 2
                    + usize::from(page.devices.next.is_some())
            }
            (View::Receiver(_), Page::Receivers(_)) => 9,
            (View::Recovery, Page::Recovery(page)) => {
                6 + 4 * usize::from(page.local.is_some())
                    + 5 * usize::from(page.server_active)
                    + usize::from(recovery_abandonable(page))
                    + 4 * usize::from(page.pending_epoch > 0)
            }
            (View::RecoveryHelp, Page::Recovery(_)) => 5,
            (View::Enrollment, Page::Enrollment(_)) => 10,
            (View::Form(Form::Begin), _) => 5,
            (View::Form(Form::Review), _) => 4,
            (View::Confirm, _) => {
                if matches!(
                    self.key_portfolio.confirmation,
                    Some(model::Command::ShareKey { .. })
                ) {
                    10
                } else if matches!(
                    self.key_portfolio.confirmation,
                    Some(model::Command::ApproveEnrollment { .. })
                ) {
                    7
                } else {
                    6
                }
            }
            _ => 1,
        }
    }
    pub(crate) fn key_portfolio_row(&self, index: usize) -> Option<Row> {
        self.key_portfolio_row_for(index, self.key_portfolio.view)
    }
    pub(crate) fn key_portfolio_row_for(&self, index: usize, view: View) -> Option<Row> {
        if index >= self.key_portfolio_rows_for(view) {
            return None;
        }
        let error = self.portfolio_visible_error(view);
        let mut row = if index == 0 && error.is_some() {
            self.portfolio_error_row(error?)
        } else {
            let index = index - usize::from(error.is_some());
            match view {
                View::List => self.portfolio_list_row(index),
                View::Key { id, version } => self.portfolio_key_row(index, id, version),
                View::Devices => self.portfolio_devices_row(index),
                View::Device(id) => self.portfolio_device_row(index, id),
                View::History => self.portfolio_history_row(index),
                View::Audit(sequence) => self.portfolio_audit_row(index, sequence),
                View::Versions(id) => self.portfolio_versions_row(index, id),
                View::Receivers => self.portfolio_receivers_row(index),
                View::Receiver(id) => self.portfolio_receiver_row(index, id),
                View::Recovery => self.portfolio_recovery_row(index),
                View::RecoveryHelp => self.portfolio_recovery_help_row(index),
                View::Enrollment => self.portfolio_enrollment_row(index),
                View::Form(form) => self.portfolio_form_row(index, form),
                View::Confirm => self.portfolio_confirmation_row(index),
                View::Loading => None,
            }
            .unwrap_or_else(|| {
                Row::new(
                    self.language()
                        .choose("Mise à jour du portefeuille", "Updating portfolio"),
                    self.language().choose(
                        "Les données validées apparaîtront ici.",
                        "Validated metadata will appear here.",
                    ),
                    Icon::Shield,
                    None,
                )
            })
        };
        let p = &self.key_portfolio.projection;
        if self.key_portfolio.pending.is_some()
            || self.key_portfolio.scheduled.is_some()
            || view != self.key_portfolio.view
        {
            row.control = None;
            row.input = None;
        } else if (p.error.is_some() || p.pending_mutation)
            && !(row.control == Some(Control::SubmitEnrollment)
                && self.portfolio_enrollment_allowed())
            && row.control.is_some_and(|control| {
                matches!(
                    control,
                    Control::Create(_)
                        | Control::Rotate
                        | Control::Revoke
                        | Control::ShareKey
                        | Control::ImportKey
                        | Control::RevokeDevice(_)
                        | Control::RevokeRecovery
                        | Control::ActivateRecovery
                        | Control::AbandonRecovery
                        | Control::SubmitEnrollment
                        | Control::ApproveEnrollment
                ) || control == Control::Confirm
                    && self.key_portfolio.confirmation != Some(model::Command::RetryPending)
            })
        {
            row.control = None;
        }
        Some(row)
    }
    fn portfolio_error_row(&self, error: AppError) -> Row {
        let tr = |fr, en| self.language().choose(fr, en);
        let pending = self.key_portfolio.projection.pending_mutation;
        let (label, detail) = if self.key_portfolio.share_capacity {
            (
                tr(
                    "Capacité de transfert de cette clé atteinte",
                    "This key’s transfer capacity is reached",
                ),
                tr(
                    "Aucune autorisation n’a été ajoutée à ce profil.",
                    "No authorization was added to this profile.",
                ),
            )
        } else if pending {
            (
                tr("Résultat à réconcilier", "Result needs reconciliation"),
                tr(
                    "Confirmez le renvoi exact avant toute autre écriture.",
                    "Confirm exact resubmission before another write.",
                ),
            )
        } else {
            match error {
                AppError::Denied | AppError::StaleInstance => (
                    tr(
                        "Autorisation refusée ou devenue obsolète",
                        "Authorization denied or stale",
                    ),
                    tr(
                        "Actualisez les identités avant de confirmer à nouveau.",
                        "Refresh identities before confirming again.",
                    ),
                ),
                AppError::Capacity => (
                    tr("Capacité du profil atteinte", "Profile capacity reached"),
                    tr(
                        "L’opération n’a pas été appliquée.",
                        "The operation was not applied.",
                    ),
                ),
                AppError::Invalid => (
                    tr("Informations à vérifier", "Check the information"),
                    tr(
                        "Vérifiez la demande puis actualisez son état.",
                        "Check the request, then refresh its status.",
                    ),
                ),
                AppError::Locked | AppError::AccountRequired | AppError::Authentication => (
                    tr("Connexion au compte nécessaire", "Account sign-in required"),
                    tr(
                        "Les métadonnées privées ont été retirées.",
                        "Private metadata has been removed.",
                    ),
                ),
                AppError::Unsupported => (
                    tr(
                        "Fonction indisponible sur cet appareil",
                        "Feature unavailable on this device",
                    ),
                    tr(
                        "Aucun résultat ni export n’a été simulé.",
                        "No result or export was simulated.",
                    ),
                ),
                _ => (
                    tr("Mise à jour impossible", "Could not update"),
                    tr(
                        "Les dernières données autorisées restent consultables.",
                        "The last authorized metadata remains available.",
                    ),
                ),
            }
        };
        Row::new(
            label,
            detail,
            Icon::Shield,
            Some(if pending {
                Control::Retry
            } else if !self.key_portfolio.projection.available {
                Control::Connect
            } else {
                Control::Reload
            }),
        )
    }
    fn portfolio_digest_row(&self, label: &str, digest: &[u8; 32], part: usize) -> Row {
        let mut detail = Formatted::default();
        let mut heading = Formatted::default();
        let _ = write!(heading, "{label} · {}/2", part.min(1) + 1);
        fingerprint(
            &mut detail,
            &digest[part.min(1) * 16..part.min(1) * 16 + 16],
        );
        Row::new(heading.as_str(), detail.as_str(), Icon::Shield, None)
    }
    fn portfolio_date_row(&self, label: &str, at: u64, empty: &str) -> Row {
        let mut detail = Formatted::default();
        if at == 0 {
            let _ = write!(detail, "{empty}");
        } else {
            date(&mut detail, at);
        }
        Row::new(label, detail.as_str(), Icon::Activity, None)
    }
    fn portfolio_refresh_row(&self, control: Control) -> Row {
        Row::new(
            self.language().choose("Actualiser", "Refresh"),
            self.language().choose(
                "Relire les métadonnées autorisées.",
                "Read authorized metadata again.",
            ),
            Icon::Refresh,
            Some(control),
        )
    }
    fn portfolio_next_row(&self, control: Control, label: &str) -> Row {
        Row::new(
            label,
            self.language().choose(
                "Huit éléments maximum par page.",
                "Up to eight records per page.",
            ),
            Icon::Arrow,
            Some(control),
        )
    }
}
fn fingerprint(out: &mut Formatted, bytes: &[u8]) {
    for (i, byte) in bytes.iter().enumerate() {
        if i > 0 && i.is_multiple_of(4) {
            let _ = write!(out, " ");
        }
        let _ = write!(out, "{byte:02x}");
    }
}
fn date(out: &mut Formatted, seconds: u64) {
    if let Some(date) = gen_hal::status::utc_date(seconds) {
        let _ = write!(
            out,
            "{:04}-{:02}-{:02} {:02}:{:02} UTC",
            date.year, date.month, date.day, date.hour, date.minute
        );
    } else {
        let _ = write!(out, "UTC · {seconds}");
    }
}
