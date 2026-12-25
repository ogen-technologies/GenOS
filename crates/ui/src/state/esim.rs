//! eUICC presentation owns bounded input and consumes service facts only.
use super::*;
use super::{connectivity::Selection, connectivity_rows::Row};
use crate::connectivity::{Command, Control, EsimControl};
use crate::icons::Icon;
use core::fmt::Write;
use gen_app_contract::connectivity::{Failure, esim as e};
use gen_desktop::text::TextBuffer;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum View {
    Card(u64),
    Install {
        euicc: u64,
        route: Option<e::NetworkRoute>,
    },
    Profile {
        euicc: u64,
        profile: u64,
    },
    Operation(u64),
}
pub(crate) struct Draft {
    pub route: Option<e::NetworkRoute>,
    pub activation: TextBuffer<{ e::ACTIVATION_BYTES }>,
    pub confirmation: TextBuffer<{ e::CONFIRMATION_BYTES }>,
}
impl Draft {
    pub const fn new() -> Self {
        Self {
            route: None,
            activation: TextBuffer::new(),
            confirmation: TextBuffer::new(),
        }
    }
    pub fn clear(&mut self) {
        self.route = None;
        self.activation.clear();
        self.confirmation.clear();
    }
}
impl Drop for Draft {
    fn drop(&mut self) {
        self.clear();
    }
}
impl UiState {
    pub(crate) fn esim_command_valid_if_confirmed(&self, command: Command) -> bool {
        matches!(command,Command::Esim(command) if self.esim_command_valid(command))
    }
    pub fn apply_esim(&mut self, mut value: e::Snapshot, epoch: u64) -> bool {
        if epoch != self.connectivity_epoch()
            || self.session_covered()
            || !value.valid()
            || self.connections.esim.as_ref().is_some_and(|old| {
                value.generation < old.generation
                    || value.generation == old.generation && value.revision <= old.revision
            })
        {
            return false;
        }
        let same_generation = self
            .connections
            .esim
            .as_ref()
            .is_none_or(|old| old.generation == value.generation);
        let offer_changed = self
            .connections
            .esim
            .as_ref()
            .is_some_and(|old| old.offer != value.offer);
        if !same_generation || !value.allowed || offer_changed {
            self.connections.esim_draft.clear();
            self.keyboard.blur();
            self.connections.focus = None;
        }
        if (!same_generation || !value.allowed)
            && let Some(request) = self
                .connections
                .pending
                .filter(|r| matches!(r.command, Command::Esim(_)))
        {
            self.connectivity_completed(
                request,
                Err(if value.allowed {
                    Failure::Stale
                } else {
                    Failure::Denied
                }),
            );
        }
        if (!same_generation || !value.allowed)
            && matches!(
                self.connections.selection,
                Selection::Esim(_) | Selection::Confirm(Command::Esim(_))
            )
        {
            self.close_connection();
        }
        if !value.allowed {
            value.clear_private();
        }
        let pending = value.pending;
        // Backend operation identity must have been accepted before a snapshot
        // may retire the corresponding command or advance to consent.
        let accepted = pending.is_some_and(|p| {
            self.connections.pending.is_some_and(|r| {
                r.generation == value.generation && matches!(r.command, Command::Esim(_))
            }) && self.connections.operation
                == Some(gen_app_contract::connectivity::Operation {
                    id: p.operation,
                    generation: value.generation,
                })
        });
        let viewed = pending.is_some_and(|p| match self.connections.selection {
            Selection::Esim(View::Operation(id)) => id == p.operation,
            _ => false,
        });
        self.connections.esim = Some(value);
        if let Some(p) = pending
            && (accepted || viewed)
        {
            let consent_handoff = p.phase == e::Phase::AwaitConsent
                && self.connections.pending.is_some_and(|r| {
                    matches!(
                        r.command,
                        Command::Esim(e::Command::Start { .. } | e::Command::Recover { .. })
                    )
                });
            if accepted && (consent_handoff || p.phase.terminal()) {
                // An observed durable workflow takes over from this request.
                // AwaitConsent and Unknown are not successful installation.
                self.connections.pending = None;
                self.connections.operation = None;
                self.connections.progress = None;
                self.connections.input_taken = false;
                self.connections.failure = self.connections.esim.as_ref().and_then(|s| s.error);
                self.connections.esim_draft.clear();
            }
            if self.connections.selection != Selection::Esim(View::Operation(p.operation)) {
                self.select_connection(
                    Selection::Esim(View::Operation(p.operation)),
                    self.last_frame,
                );
            }
        }
        self.mark_dirty();
        true
    }
    /// Cancellation is a new request for the same admitted workflow. It may
    /// replace its in-flight Start/Consent request, whose late events become stale.
    pub(super) fn esim_can_cancel(&self, command: e::Command) -> bool {
        let e::Command::Cancel {
            operation,
            revision,
        } = command
        else {
            return false;
        };
        !self.session_covered()
            && self.connections.esim.as_ref().is_some_and(|s| {
                s.allowed
                    && s.pending.is_some_and(|p| {
                        p.operation == operation
                            && p.revision == revision
                            && p.can_cancel
                            && !p.phase.terminal()
                    })
                    && self.connections.pending.is_some_and(|r| {
                        r.generation == s.generation
                            && matches!(
                                r.command,
                                Command::Esim(
                                    e::Command::Start { .. } | e::Command::Consent { .. }
                                )
                            )
                    })
                    && self.connections.operation
                        == Some(gen_app_contract::connectivity::Operation {
                            id: operation,
                            generation: s.generation,
                        })
            })
    }
    pub(crate) fn esim_available(&self) -> bool {
        !self.session_covered()
            && self.connections.pending.is_none()
            && self.connections.esim.as_ref().is_some_and(|s| s.allowed)
    }
    pub(crate) fn connectivity_secret(&self, field: u8) -> &str {
        if matches!(self.connections.selection, Selection::Esim(_)) {
            if field == 2 {
                self.connections.esim_draft.confirmation.as_str()
            } else {
                self.connections.esim_draft.activation.as_str()
            }
        } else if field == 2 {
            self.connections.input.confirmation.as_str()
        } else {
            self.connections.input.secret.as_str()
        }
    }
    pub(super) fn esim_action(&mut self, control: EsimControl, now: u64) -> Option<Effect> {
        if self.screen.settings_page() != Some(crate::settings::SettingsPage::Cellular) {
            return None;
        }
        let snapshot = self.connections.esim.as_ref()?;
        let view = match control {
            EsimControl::Card(id) if snapshot.cards.iter().flatten().any(|c| c.id == id) => {
                View::Card(id)
            }
            EsimControl::Install(euicc)
                if self.esim_available()
                    && snapshot
                        .cards
                        .iter()
                        .flatten()
                        .any(|c| c.id == euicc && c.can_install)
                    && snapshot.pending.is_none_or(|p| {
                        matches!(p.phase, e::Phase::Complete | e::Phase::Rejected)
                    }) =>
            {
                self.connections.esim_draft.clear();
                View::Install { euicc, route: None }
            }
            EsimControl::Profile { euicc, profile }
                if snapshot
                    .profiles
                    .iter()
                    .flatten()
                    .any(|p| p.id == profile && p.euicc == euicc) =>
            {
                View::Profile { euicc, profile }
            }
            EsimControl::Operation(id) if snapshot.pending.is_some_and(|p| p.operation == id) => {
                View::Operation(id)
            }
            EsimControl::Route(route)
                if snapshot
                    .routes
                    .iter()
                    .flatten()
                    .any(|r| r.identity == route) =>
            {
                match self.connections.selection {
                    Selection::Esim(View::Install { euicc, .. }) => {
                        self.connections.selection = Selection::Esim(View::Install {
                            euicc,
                            route: Some(route),
                        });
                    }
                    Selection::Esim(View::Profile { .. } | View::Operation(_)) => {
                        self.connections.esim_draft.route = Some(route);
                    }
                    _ => return None,
                }
                self.mark_dirty();
                return None;
            }
            _ => return None,
        };
        if self.connections.selection != Selection::Esim(view) {
            self.connections.esim_draft.clear();
        }
        self.select_connection(Selection::Esim(view), now);
        None
    }
    pub(super) fn esim_submit_enabled(&self) -> bool {
        self.esim_submit_command()
            .is_some_and(|command| self.esim_command_valid(command))
    }
    pub(super) fn esim_submit_command(&self) -> Option<e::Command> {
        match self.connections.selection {
            Selection::Esim(View::Install {
                euicc,
                route: Some(route),
            }) => Some(e::Command::Start { euicc, route }),
            Selection::Esim(View::Operation(id)) => self
                .connections
                .esim
                .as_ref()?
                .pending
                .filter(|p| p.operation == id && p.phase == e::Phase::AwaitConsent)
                .map(|p| e::Command::Consent {
                    operation: p.operation,
                    revision: p.revision,
                    accepted: true,
                }),
            _ => None,
        }
    }
    pub(super) fn esim_command_valid(&self, command: e::Command) -> bool {
        if self.screen.settings_page() != Some(crate::settings::SettingsPage::Cellular)
            || !(self.esim_available() || self.esim_can_cancel(command))
        {
            return false;
        }
        let Some(s) = self.connections.esim.as_ref() else {
            return false;
        };
        let ready = s
            .pending
            .is_none_or(|p| matches!(p.phase, e::Phase::Complete | e::Phase::Rejected));
        match command {
            e::Command::Start { euicc, route } => {
                ready
                    && s.cards
                        .iter()
                        .flatten()
                        .any(|c| c.id == euicc && c.can_install)
                    && s.routes.iter().flatten().any(|r| r.identity == route)
                    && self.connections.selection
                        == Selection::Esim(View::Install {
                            euicc,
                            route: Some(route),
                        })
                    && {
                        let code = self.connections.esim_draft.activation.as_str();
                        !code.is_empty()
                            && code.is_ascii()
                            && (code.starts_with("LPA:1$") || code.starts_with("1$"))
                            && !code.bytes().any(|b| b.is_ascii_control())
                    }
            }
            e::Command::Consent {
                operation,
                revision,
                accepted,
            } => {
                s.pending.is_some_and(|p| {
                    p.operation == operation
                        && p.revision == revision
                        && p.phase == e::Phase::AwaitConsent
                }) && self.connections.selection == Selection::Esim(View::Operation(operation))
                    && (!accepted
                        || s.offer.as_ref().is_some_and(|offer| {
                            !offer.confirmation_required
                                || !self.connections.esim_draft.confirmation.as_str().is_empty()
                        }))
            }
            e::Command::Cancel {
                operation,
                revision,
            } => s.pending.is_some_and(|p| {
                p.operation == operation
                    && p.revision == revision
                    && p.can_cancel
                    && !p.phase.terminal()
            }),
            e::Command::Recover {
                operation,
                revision,
                route,
            } => {
                self.connections.esim_draft.route == Some(route)
                    && s.routes.iter().flatten().any(|r| r.identity == route)
                    && s.pending.is_some_and(|p| {
                        p.operation == operation
                            && p.revision == revision
                            && p.can_recover
                            && p.phase == e::Phase::Unknown
                    })
            }
            e::Command::Manage {
                euicc,
                profile,
                action,
                route,
            } => {
                ready
                    && self.connections.esim_draft.route == Some(route)
                    && s.routes.iter().flatten().any(|r| r.identity == route)
                    && s.cards
                        .iter()
                        .flatten()
                        .any(|c| c.id == euicc && c.can_manage)
                    && self.connections.selection == Selection::Confirm(Command::Esim(command))
                    && s.profiles.iter().flatten().any(|p| {
                        p.id == profile
                            && p.euicc == euicc
                            && match action {
                                e::Management::Enable => p.state == e::ProfileState::Disabled,
                                e::Management::Disable => p.state == e::ProfileState::Enabled,
                                e::Management::Delete => p.state == e::ProfileState::Disabled,
                            }
                    })
            }
        }
    }
    pub(super) fn focus_esim(&mut self, index: u8, now: u64) {
        let allowed = match self.connections.selection {
            Selection::Esim(View::Install { .. }) => index == 1,
            Selection::Esim(View::Operation(_)) => {
                index == 2
                    && self.connections.esim.as_ref().is_some_and(|s| {
                        s.pending.is_some_and(|p| p.phase == e::Phase::AwaitConsent)
                            && s.offer.as_ref().is_some_and(|o| o.confirmation_required)
                    })
            }
            _ => false,
        };
        if !allowed {
            return;
        }
        self.connections.focus = Some(index);
        self.keyboard.focus_context(
            crate::keyboard::Context {
                kind: crate::keyboard::InputKind::Text,
                sensitive: true,
            },
            now,
            0,
            self.reduced_motion,
        );
        self.mark_dirty();
    }
    pub(super) fn edit_esim(&mut self, edit: Edit, now: u64) -> Option<Effect> {
        if let Edit::Insert(c) = edit
            && (c.is_control() || !c.is_ascii())
        {
            return None;
        }
        fn apply<const N: usize>(input: &mut TextBuffer<N>, action: Edit) {
            match action {
                Edit::Insert(c) => {
                    input.insert(c);
                }
                Edit::Backspace => {
                    input.delete_backward();
                }
                Edit::Clear => input.clear(),
                Edit::Move(n) => input.move_cursor(n),
                Edit::Submit => {}
            }
        }
        if self.connections.focus == Some(2) {
            apply(&mut self.connections.esim_draft.confirmation, edit);
        } else {
            apply(&mut self.connections.esim_draft.activation, edit);
        }
        self.keyboard.reset_caret(now);
        self.mark_dirty();
        None
    }
    pub(crate) fn cellular_base_count(&self) -> usize {
        let empty_card = self
            .connections
            .esim
            .as_ref()
            .is_some_and(|s| s.cards.iter().any(Option::is_some));
        self.connections
            .cellular
            .as_ref()
            .map_or(usize::from(!empty_card), |s| {
                s.subscriptions
                    .iter()
                    .flatten()
                    .count()
                    .max(usize::from(!empty_card))
                    + usize::from(s.reconciliation_required)
            })
    }
    pub(crate) fn esim_root_count(&self) -> usize {
        self.connections
            .esim
            .as_ref()
            .map_or(0, |s| s.cards.iter().flatten().count().max(1))
    }
    pub(crate) fn esim_root_row(&self, index: usize) -> Option<Row> {
        let s = self.connections.esim.as_ref()?;
        let tr = |fr, en| self.language().choose(fr, en);
        let Some(card) = s.cards.iter().flatten().nth(index) else {
            return (index == 0).then(|| {
                Row::new(
                    tr("eSIM indisponible", "eSIM unavailable"),
                    tr("Aucune eUICC observée", "No eUICC observed"),
                    Icon::Shield,
                    None,
                )
            });
        };
        let mut row = Row::new(
            "",
            if s.allowed {
                tr("Profils et installation", "Profiles and installation")
            } else {
                tr("Accès refusé", "Access denied")
            },
            Icon::Shield,
            Some(Control::Esim(EsimControl::Card(card.id))),
        );
        let _ = write!(
            row.label,
            "eSIM {} · {}",
            u16::from(card.slot) + 1,
            u16::from(card.port) + 1
        );
        Some(row)
    }
    fn esim_route_row(&self, index: usize) -> Option<Row> {
        let s = self.connections.esim.as_ref()?;
        let tr = |fr, en| self.language().choose(fr, en);
        if let Some(route) = s.routes.iter().flatten().nth(index) {
            let mut row = Row::new(
                route.label.as_str(),
                tr("Réseau de cette opération", "Network for this operation"),
                Icon::Wifi,
                self.esim_available()
                    .then_some(Control::Esim(EsimControl::Route(route.identity))),
            );
            row.checked = self.connections.esim_draft.route == Some(route.identity);
            Some(row)
        } else {
            (index == 0).then(|| {
                Row::new(
                    tr(
                        "Aucun réseau autorisé disponible",
                        "No authorized network available",
                    ),
                    tr(
                        "Connectez le Wi-Fi dans les Paramètres",
                        "Connect Wi-Fi in Settings",
                    ),
                    Icon::Wifi,
                    None,
                )
            })
        }
    }
    pub(crate) fn esim_row_count(&self, view: View) -> usize {
        let Some(s) = self.connections.esim.as_ref() else {
            return 1;
        };
        match view {
            View::Card(id) => {
                2 + s
                    .profiles
                    .iter()
                    .flatten()
                    .filter(|p| p.euicc == id)
                    .count()
                    .max(1)
                    + usize::from(s.pending.is_some_and(|p| p.euicc == id))
            }
            View::Install { .. } => 3 + s.routes.iter().flatten().count().max(1),
            View::Profile { .. } => 4 + s.routes.iter().flatten().count().max(1),
            View::Operation(_) => {
                if s.pending.is_some_and(|p| p.phase == e::Phase::AwaitConsent) {
                    4 + usize::from(s.offer.as_ref().is_some_and(|o| o.confirmation_required))
                } else {
                    2 + usize::from(
                        s.pending
                            .is_some_and(|p| p.phase == e::Phase::Unknown && p.can_recover),
                    ) * s.routes.iter().flatten().count().max(1)
                }
            }
        }
    }
    pub(crate) fn esim_row(&self, view: View, mut index: usize) -> Option<Row> {
        let tr = |fr, en| self.language().choose(fr, en);
        let Some(s) = self.connections.esim.as_ref() else {
            return Some(Row::new(
                tr("eSIM indisponible", "eSIM unavailable"),
                "",
                Icon::Shield,
                None,
            ));
        };
        let available = self.esim_available();
        Some(match view {
            View::Card(id) => {
                if index == 0 {
                    Row::new(
                        tr("Profils eSIM", "eSIM profiles"),
                        tr(
                            "Aucun profil n’est activé sans confirmation",
                            "Profiles never activate without confirmation",
                        ),
                        Icon::Shield,
                        None,
                    )
                } else if index == 1 {
                    Row::new(
                        tr("Ajouter un profil eSIM", "Add eSIM profile"),
                        tr(
                            "Code d’activation et réseau requis",
                            "Activation code and network required",
                        ),
                        Icon::Plus,
                        (available
                            && s.cards
                                .iter()
                                .flatten()
                                .any(|c| c.id == id && c.can_install)
                            && s.pending.is_none_or(|p| {
                                matches!(p.phase, e::Phase::Complete | e::Phase::Rejected)
                            }))
                        .then_some(Control::Esim(EsimControl::Install(id))),
                    )
                } else {
                    index -= 2;
                    if let Some(p) = s.pending.filter(|p| p.euicc == id) {
                        if index == 0 {
                            return Some(Row::new(
                                phase(p.phase, self.language()),
                                tr("Consulter cette opération", "Review operation"),
                                Icon::Refresh,
                                Some(Control::Esim(EsimControl::Operation(p.operation))),
                            ));
                        }
                        index -= 1;
                    }
                    if let Some(p) = s
                        .profiles
                        .iter()
                        .filter_map(Option::as_ref)
                        .filter(|p| p.euicc == id)
                        .nth(index)
                    {
                        Row::new(
                            p.name.as_str(),
                            profile_state(p.state, self.language()),
                            Icon::Shield,
                            Some(Control::Esim(EsimControl::Profile {
                                euicc: id,
                                profile: p.id,
                            })),
                        )
                    } else {
                        Row::new(
                            tr("Aucun profil installé", "No installed profile"),
                            if s.cards
                                .iter()
                                .flatten()
                                .any(|c| c.id == id && c.can_install)
                            {
                                tr(
                                    "La carte peut recevoir son premier profil",
                                    "The card can receive its first profile",
                                )
                            } else {
                                tr(
                                    "Installation non disponible sur ce périphérique",
                                    "Installation unavailable on this device",
                                )
                            },
                            Icon::Shield,
                            None,
                        )
                    }
                }
            }
            View::Install { route, .. } => {
                if index == 0 {
                    Row::new(
                        tr(
                            "Choisir le réseau de téléchargement",
                            "Choose the download network",
                        ),
                        tr(
                            "Aucune bascule automatique",
                            "No automatic network switching",
                        ),
                        Icon::Wifi,
                        None,
                    )
                } else {
                    index -= 1;
                    let routes = s.routes.iter().flatten().count().max(1);
                    if index < routes {
                        if let Some(r) = s.routes.iter().flatten().nth(index) {
                            let mut row = Row::new(
                                r.label.as_str(),
                                "",
                                Icon::Wifi,
                                available.then_some(Control::Esim(EsimControl::Route(r.identity))),
                            );
                            row.checked = route == Some(r.identity);
                            row
                        } else {
                            Row::new(
                                tr(
                                    "Aucun réseau autorisé disponible",
                                    "No authorized network available",
                                ),
                                tr(
                                    "Connectez le Wi-Fi dans les Paramètres",
                                    "Connect Wi-Fi in Settings",
                                ),
                                Icon::Wifi,
                                None,
                            )
                        }
                    } else if index == routes {
                        let mut row = Row::new(
                            tr("Code d’activation", "Activation code"),
                            "",
                            Icon::Lock,
                            available.then_some(Control::Focus(1)),
                        );
                        row.field = Some(1);
                        row
                    } else {
                        Row::new(
                            tr("Vérifier l’offre", "Check the offer"),
                            tr(
                                "L’installation demandera votre accord",
                                "Installation requires your consent",
                            ),
                            Icon::Check,
                            self.esim_submit_enabled().then_some(Control::Submit),
                        )
                    }
                }
            }
            View::Profile { euicc, profile } => {
                let p = s
                    .profiles
                    .iter()
                    .flatten()
                    .find(|p| p.id == profile && p.euicc == euicc)?;
                if index == 0 {
                    Row::new(
                        p.name.as_str(),
                        profile_state(p.state, self.language()),
                        Icon::Shield,
                        None,
                    )
                } else {
                    let routes = s.routes.iter().flatten().count().max(1);
                    if index <= routes {
                        return self.esim_route_row(index - 1);
                    }
                    index -= routes;
                    let action = [
                        e::Management::Enable,
                        e::Management::Disable,
                        e::Management::Delete,
                    ][index - 1];
                    let route =
                        self.connections.esim_draft.route.filter(|route| {
                            s.routes.iter().flatten().any(|r| r.identity == *route)
                        });
                    let permitted = available
                        && s.pending.is_none_or(|p| {
                            matches!(p.phase, e::Phase::Complete | e::Phase::Rejected)
                        })
                        && s.cards
                            .iter()
                            .flatten()
                            .any(|c| c.id == euicc && c.can_manage)
                        && match action {
                            e::Management::Enable | e::Management::Delete => {
                                p.state == e::ProfileState::Disabled
                            }
                            e::Management::Disable => p.state == e::ProfileState::Enabled,
                        };
                    let mut row = Row::new(
                        match action {
                            e::Management::Enable => tr("Activer ce profil", "Enable profile"),
                            e::Management::Disable => tr("Désactiver ce profil", "Disable profile"),
                            e::Management::Delete => tr("Supprimer ce profil", "Delete profile"),
                        },
                        tr("Une confirmation est nécessaire", "Confirmation required"),
                        Icon::Shield,
                        route.filter(|_| permitted).map(|route| {
                            Control::Confirm(Command::Esim(e::Command::Manage {
                                euicc,
                                profile,
                                action,
                                route,
                            }))
                        }),
                    );
                    row.destructive = action == e::Management::Delete;
                    row
                }
            }
            View::Operation(id) => {
                let p = s.pending.filter(|p| p.operation == id)?;
                if index == 0 {
                    Row::new(
                        phase(p.phase, self.language()),
                        if p.phase == e::Phase::Unknown {
                            tr(
                                "Aucune nouvelle installation automatique",
                                "No automatic reinstall",
                            )
                        } else {
                            tr(
                                "État confirmé par le service",
                                "State confirmed by the service",
                            )
                        },
                        Icon::Refresh,
                        None,
                    )
                } else if p.phase == e::Phase::AwaitConsent {
                    let offer = s.offer.as_ref()?;
                    if index == 1 {
                        Row::new(
                            offer.profile.as_str(),
                            offer.operator.as_str(),
                            Icon::Shield,
                            None,
                        )
                    } else if index == 2 && offer.confirmation_required {
                        let mut row = Row::new(
                            tr("Code de confirmation", "Confirmation code"),
                            "",
                            Icon::Lock,
                            available.then_some(Control::Focus(2)),
                        );
                        row.field = Some(2);
                        row
                    } else {
                        if offer.confirmation_required {
                            index -= 1;
                        }
                        if index == 2 {
                            Row::new(
                                tr("Accepter et installer", "Accept and install"),
                                tr(
                                    "Ce profil sera ajouté à la carte",
                                    "The profile will be added to the card",
                                ),
                                Icon::Check,
                                self.esim_submit_enabled().then_some(Control::Submit),
                            )
                        } else {
                            Row::new(
                                tr("Refuser l’offre", "Decline offer"),
                                "",
                                Icon::Close,
                                available.then_some(Control::Request(Command::Esim(
                                    e::Command::Consent {
                                        operation: id,
                                        revision: p.revision,
                                        accepted: false,
                                    },
                                ))),
                            )
                        }
                    }
                } else {
                    if p.phase == e::Phase::Unknown && p.can_recover {
                        let routes = s.routes.iter().flatten().count().max(1);
                        if index <= routes {
                            return self.esim_route_row(index - 1);
                        }
                        return Some(Row::new(
                            tr("Vérifier l’état de la carte", "Reconcile card state"),
                            tr(
                                "Choisissez un réseau ; aucune réinstallation",
                                "Choose a network; no reinstall",
                            ),
                            Icon::Refresh,
                            self.connections
                                .esim_draft
                                .route
                                .filter(|route| {
                                    available
                                        && s.routes.iter().flatten().any(|r| r.identity == *route)
                                })
                                .map(|route| {
                                    Control::Request(Command::Esim(e::Command::Recover {
                                        operation: id,
                                        revision: p.revision,
                                        route,
                                    }))
                                }),
                        ));
                    }
                    let cancellable = !p.phase.terminal() && p.can_cancel;
                    Row::new(
                        if cancellable {
                            tr("Annuler l’opération", "Cancel operation")
                        } else {
                            tr("Revenir aux profils", "Return to profiles")
                        },
                        "",
                        Icon::Refresh,
                        if cancellable {
                            {
                                let command = e::Command::Cancel {
                                    operation: id,
                                    revision: p.revision,
                                };
                                (available || self.esim_can_cancel(command))
                                    .then_some(Control::Request(Command::Esim(command)))
                            }
                        } else {
                            Some(Control::Esim(EsimControl::Card(p.euicc)))
                        },
                    )
                }
            }
        })
    }
}
fn phase(value: e::Phase, lang: gen_system::locale::Language) -> &'static str {
    let (fr, en) = match value {
        e::Phase::ReadingCard => ("Lecture de l’eUICC…", "Reading eUICC…"),
        e::Phase::Authenticating => ("Vérification de l’opérateur…", "Authenticating carrier…"),
        e::Phase::AwaitConsent => ("Votre accord est nécessaire", "Your consent is required"),
        e::Phase::Downloading => ("Téléchargement du profil…", "Downloading profile…"),
        e::Phase::Installing => ("Installation sur la carte…", "Installing on card…"),
        e::Phase::Notifying => ("Confirmation auprès de l’opérateur…", "Notifying carrier…"),
        e::Phase::Cancelling => (
            "Annulation auprès de l’opérateur…",
            "Cancelling with the carrier…",
        ),
        e::Phase::Reconciling => (
            "Vérification de l’état de la carte…",
            "Reconciling card state…",
        ),
        e::Phase::Complete => ("Opération confirmée", "Operation confirmed"),
        e::Phase::Unknown => (
            "Résultat incertain · vérification requise",
            "Unknown result · reconciliation required",
        ),
        e::Phase::Rejected => (
            "Opération refusée ou annulée",
            "Operation rejected or cancelled",
        ),
    };
    lang.choose(fr, en)
}
fn profile_state(value: e::ProfileState, lang: gen_system::locale::Language) -> &'static str {
    lang.choose(
        match value {
            e::ProfileState::Enabled => "Activé",
            e::ProfileState::Disabled => "Désactivé",
            e::ProfileState::Unknown => "État à vérifier",
        },
        match value {
            e::ProfileState::Enabled => "Enabled",
            e::ProfileState::Disabled => "Disabled",
            e::ProfileState::Unknown => "State unknown",
        },
    )
}
