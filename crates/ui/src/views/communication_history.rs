//! Fixed-size journal pages within Communication; drawing only borrows records.
use super::*;
use crate::launcher_space::LauncherLayout;
use core::fmt::Write;
use gen_app_contract::{
    AppError,
    communication::{
        CallsPage, HistoryEntry, HistoryFilter, HistoryKind, HistoryState, Route, TimestampKind,
    },
};
pub(crate) fn filter(route: Route) -> Option<HistoryFilter> {
    match route {
        Route::Messages | Route::Conversation { .. } => Some(HistoryFilter::Messages),
        Route::Calls(CallsPage::History(f)) => Some(HistoryFilter::Calls(f)),
        Route::HistoryEntry { filter, .. } => Some(filter),
        _ => None,
    }
}
fn viewport(l: LauncherLayout, route: Route) -> Rect {
    let b = l.communication_body();
    let top = b.y
        + if matches!(filter(route), Some(HistoryFilter::Calls(_))) {
            120
        } else if matches!(
            route,
            Route::Conversation { .. } | Route::HistoryEntry { .. }
        ) {
            0
        } else {
            84
        };
    Rect::new(b.x + 24, top, b.w - 48, (b.y + b.h - 64 - top).max(0))
}
fn footer(l: LauncherLayout, next: bool) -> Rect {
    let body = l.communication_body();
    Rect::new(
        if next {
            body.x + body.w / 2 + 6
        } else {
            body.x + 24
        },
        body.y + body.h - 52,
        body.w / 2 - 30,
        44,
    )
}
fn compose(l: LauncherLayout) -> Rect {
    let body = l.communication_body();
    Rect::new(body.x + 24, body.y, body.w - 48, 68)
}
fn row(area: Rect, index: usize, offset: i32) -> Rect {
    Rect::new(area.x, area.y + index as i32 * 136 - offset, area.w, 128)
}
fn expanded(route: Route) -> bool {
    matches!(
        route,
        Route::HistoryEntry { .. } | Route::Conversation { .. }
    )
}
fn entry_height(entry: &HistoryEntry, width: i32) -> i32 {
    116 + crate::components::flow_text_height(entry.text.as_str(), width - 32, Font::Body)
        + if matches!(
            entry.kind,
            HistoryKind::IncomingMms | HistoryKind::OutgoingMms
        ) {
            28
        } else {
            0
        }
        + if entry.partial || entry.continuation.is_some() {
            28
        } else {
            0
        }
}
pub(super) fn metadata(entry: &HistoryEntry, ui: &UiState) -> Text {
    let mut text = Text::default();
    if entry.subscription != 0 {
        let _ = write!(
            text,
            "{} #{} · ",
            ui.language().choose("Ligne", "Line"),
            entry.subscription
        );
    }
    let date = (entry.timestamp_kind == TimestampKind::Utc)
        .then(|| gen_hal::status::utc_date(entry.at))
        .flatten();
    if let Some(d) = date {
        let _ = write!(
            text,
            "{:02}/{:02}/{} · {:02}:{:02} UTC",
            d.day, d.month, d.year, d.hour, d.minute
        );
    } else {
        let _ = text.write_str(
            ui.language()
                .choose("Date civile indisponible", "Calendar time unavailable"),
        );
    }
    text
}
fn matching_page(
    ui: &UiState,
    route: Route,
) -> Option<&gen_app_contract::communication::HistoryPage> {
    let f = filter(route)?;
    ui.communication.projection.history.as_ref().filter(|p| {
        p.filter == f
            && p.detail == matches!(route, Route::HistoryEntry { .. })
            && p.conversation.map(|id| id.value)
                == match route {
                    Route::Conversation { anchor } => Some(anchor),
                    _ => None,
                }
    })
}
fn mms_detail(ui: &UiState, route: Route) -> Option<&gen_app_contract::communication::MmsDetail> {
    let Route::HistoryEntry {
        filter: HistoryFilter::Messages,
        id,
    } = route
    else {
        return None;
    };
    ui.communication
        .projection
        .mms
        .as_ref()
        .filter(|m| m.id.value == id)
}
pub(crate) fn scroll_max(ui: &UiState, now: u64) -> i32 {
    let l = ui.launcher_layout(now);
    let area = viewport(l, ui.communication.route);
    if let Some(detail) = mms_detail(ui, ui.communication.route) {
        return (60 + super::communication_mms::height(detail, area.w) - area.h).max(0);
    }
    let height = matching_page(ui, ui.communication.route).map_or(0, |p| {
        if expanded(ui.communication.route) {
            60 + p
                .entries
                .iter()
                .flatten()
                .map(|entry| entry_height(entry, area.w) + 8)
                .sum::<i32>()
        } else {
            p.entries.iter().flatten().count() as i32 * 136
        }
    });
    (height - area.h).max(0)
}
pub(crate) fn draw(
    c: &mut Canvas<'_>,
    ui: &UiState,
    route: Route,
    l: LauncherLayout,
    _now: u64,
    b: crate::Backdrop<'_>,
) {
    let area = viewport(l, route);
    let detail = expanded(route);
    if !detail && filter(route) == Some(HistoryFilter::Messages) {
        let action = compose(l);
        Material::Control.paint(c, action, 24, Some(b), ui.high_contrast);
        icons::draw(c, Icon::Plus, action.x + 16, action.y + 20, 26, MINT);
        fitted(
            c,
            action.x + 56,
            action.y + 14,
            action.w - 76,
            ui.language().choose("Nouveau message", "New message"),
            Font::Label,
            INK,
        );
        fitted(
            c,
            action.x + 56,
            action.y + 39,
            action.w - 76,
            ui.language()
                .choose("Votre brouillon reste conservé", "Your draft is retained"),
            Font::Small,
            SECONDARY,
        );
    }
    let mut content = area;
    if detail {
        let header = Rect::new(area.x, area.y, area.w, 48);
        let back = layout::navigation::back(header, ui.handedness());
        let title = layout::navigation::title(header, ui.handedness());
        round_button(c, back, Icon::Back, SECONDARY, false);
        fitted(
            c,
            title.x,
            title.y + 14,
            title.w,
            if matches!(route, Route::Conversation { .. }) {
                ui.language().choose("Conversation", "Conversation")
            } else {
                ui.language().choose("Détail", "Details")
            },
            Font::Label,
            INK,
        );
        content.y += 60;
        content.h = (content.h - 60).max(0);
    }
    let oldclip = c.clip();
    c.clip_content(content);
    let Some(page) = matching_page(ui, route) else {
        paragraph(
            c,
            Rect::new(content.x + 16, content.y + 24, content.w - 32, 90),
            {
                let (fr, en) = ui
                    .communication
                    .projection
                    .error
                    .map(error_label)
                    .unwrap_or(("Chargement de l’historique…", "Loading history…"));
                ui.language().choose(fr, en)
            },
            Font::Label,
            SECONDARY,
        );
        c.set_clip(oldclip);
        paging(c, ui, l, b, false);
        return;
    };
    if let Some(detail) = mms_detail(ui, route)
        && page.error.is_none()
        && ui.communication.projection.error.is_none()
    {
        super::communication_mms::draw(c, ui, detail, content, b);
        c.set_clip(oldclip);
        paging(c, ui, l, b, false);
        return;
    }
    if let Some(error) = page.error.or(ui.communication.projection.error) {
        let (fr, en) = error_label(error);
        paragraph(
            c,
            Rect::new(content.x + 16, content.y + 24, content.w - 32, 90),
            ui.language().choose(fr, en),
            Font::Label,
            SECONDARY,
        );
    } else {
        let offset = ui.communication_scroll_offset();
        let mut count = 0;
        let mut preceding = 0;
        for (i, entry) in page.entries.iter().flatten().enumerate() {
            if let Route::HistoryEntry { id, .. } = route
                && entry.id.value != id
            {
                continue;
            }
            count += 1;
            let r = if detail {
                Rect::new(
                    content.x,
                    content.y + preceding - offset,
                    content.w,
                    entry_height(entry, content.w),
                )
            } else {
                row(content, i, offset)
            };
            preceding += r.h + 8;
            if r.y + r.h <= content.y || r.y >= content.y + content.h {
                continue;
            }
            Material::Card.paint(c, r, 22, Some(b), ui.high_contrast);
            icons::draw(
                c,
                if matches!(
                    entry.kind,
                    HistoryKind::IncomingSms
                        | HistoryKind::OutgoingSms
                        | HistoryKind::IncomingMms
                        | HistoryKind::OutgoingMms
                ) {
                    Icon::Message
                } else {
                    Icon::Call
                },
                r.x + 16,
                r.y + 16,
                24,
                MINT,
            );
            fitted(
                c,
                r.x + 54,
                r.y + 16,
                r.w - 72,
                if entry.number.is_empty() {
                    ui.language()
                        .choose("Numéro non disponible", "Number unavailable")
                } else {
                    entry.number.as_str()
                },
                Font::Label,
                INK,
            );
            let (fr, en) = label(entry.state, entry.kind);
            fitted(
                c,
                r.x + 16,
                r.y + 46,
                r.w - 32,
                ui.language().choose(fr, en),
                Font::Small,
                if entry.state == HistoryState::Failed {
                    RED
                } else {
                    SECONDARY
                },
            );
            let info = metadata(entry, ui);
            fitted(
                c,
                r.x + 16,
                r.y + 72,
                r.w - 32,
                info.as_str(),
                Font::Small,
                SECONDARY,
            );
            if detail {
                if entry.partial || entry.continuation.is_some() {
                    let mut continuation = Text::default();
                    if let Some(part) = entry.continuation {
                        let _ = write!(
                            continuation,
                            "{} {}/{}",
                            ui.language().choose("Message · partie", "Message · part"),
                            part.part + 1,
                            part.total
                        );
                    }
                    fitted(
                        c,
                        r.x + 16,
                        r.y + 100,
                        r.w - 32,
                        if entry.continuation.is_some() {
                            continuation.as_str()
                        } else {
                            ui.language().choose(
                                "Fragment reçu · assemblage incomplet",
                                "Received fragment · incomplete assembly",
                            )
                        },
                        Font::Small,
                        MINT,
                    );
                }
                if matches!(
                    entry.kind,
                    HistoryKind::IncomingMms | HistoryKind::OutgoingMms
                ) {
                    fitted(
                        c,
                        r.x + 16,
                        r.y + r.h - 28,
                        r.w - 32,
                        ui.language()
                            .choose("Pièces jointes · ouvrir", "Attachments · open"),
                        Font::Small,
                        MINT,
                    );
                }
                crate::components::flow_text(
                    c,
                    Rect::new(
                        r.x + 16,
                        r.y + 100
                            + if entry.partial || entry.continuation.is_some() {
                                28
                            } else {
                                0
                            },
                        r.w - 32,
                        r.h - 116,
                    ),
                    entry.text.as_str(),
                    Font::Body,
                    INK,
                );
            } else {
                fitted(
                    c,
                    r.x + 16,
                    r.y + 100,
                    r.w - 32,
                    if entry.partial {
                        ui.language().choose(
                            "Fragment reçu · ouvrir le détail",
                            "Received fragment · open details",
                        )
                    } else {
                        entry.text.as_str()
                    },
                    Font::Small,
                    SECONDARY,
                );
            }
        }
        if count == 0 {
            paragraph(
                c,
                Rect::new(content.x + 16, content.y + 24, content.w - 32, 90),
                ui.language()
                    .choose("Aucun élément dans cette page", "No entries on this page"),
                Font::Label,
                SECONDARY,
            );
        }
    }
    c.set_clip(oldclip);
    paging(c, ui, l, b, page.next.is_some());
}
fn paging(
    c: &mut Canvas<'_>,
    ui: &UiState,
    l: LauncherLayout,
    b: crate::Backdrop<'_>,
    has_next: bool,
) {
    for next in [false, true] {
        let r = footer(l, next);
        let enabled = !ui.communication_loading() && (!next || has_next);
        Material::Control.paint(c, r, 22, Some(b), ui.high_contrast);
        icons::draw(
            c,
            if next { Icon::Down } else { Icon::Refresh },
            r.x + 12,
            r.y + 11,
            22,
            if enabled { MINT } else { MUTED },
        );
        fitted(
            c,
            r.x + 42,
            r.y + 14,
            r.w - 52,
            ui.language().choose(
                if next { "Plus anciens" } else { "Actualiser" },
                if next { "Older" } else { "Refresh" },
            ),
            Font::Small,
            if enabled { INK } else { MUTED },
        );
    }
}

pub(super) fn label(state: HistoryState, kind: HistoryKind) -> (&'static str, &'static str) {
    match (kind, state) {
        (HistoryKind::IncomingCall, HistoryState::Ended) => {
            return ("Appel reçu · terminé", "Incoming call · ended");
        }
        (HistoryKind::OutgoingCall, HistoryState::Ended) => {
            return ("Appel émis · terminé", "Outgoing call · ended");
        }
        (HistoryKind::IncomingCall, HistoryState::Unknown) => {
            return (
                "Appel entrant · résultat inconnu",
                "Incoming call · unknown result",
            );
        }
        (HistoryKind::OutgoingCall, HistoryState::Unknown) => {
            return (
                "Appel sortant · résultat inconnu",
                "Outgoing call · unknown result",
            );
        }
        _ => {}
    }
    match state {
        HistoryState::PendingDownload => (
            "MMS à télécharger · votre accord est requis",
            "MMS download requires your consent",
        ),
        HistoryState::Intent => ("Demande enregistrée", "Request recorded"),
        HistoryState::InFlight => ("Transmission en cours", "Submitting"),
        HistoryState::Submitted => (
            "Transmis à l’opérateur · livraison non confirmée",
            "Submitted to carrier · delivery unconfirmed",
        ),
        HistoryState::Delivered => ("Livraison confirmée", "Delivery confirmed"),
        HistoryState::Failed => ("Échec confirmé", "Confirmed failure"),
        HistoryState::Unknown => (
            "Résultat inconnu · aucun nouvel envoi automatique",
            "Unknown result · no automatic retry",
        ),
        HistoryState::Received => ("Reçu", "Received"),
        HistoryState::Ringing => ("Sonnerie", "Ringing"),
        HistoryState::Active => ("Appel actif", "Active call"),
        HistoryState::Ended => ("Appel terminé", "Call ended"),
        HistoryState::Missed => ("Appel manqué", "Missed call"),
    }
}
pub(crate) fn hit(ui: &UiState, l: LauncherLayout, x: i32, y: i32, _now: u64) -> Option<Action> {
    let route = ui.communication.route;
    let f = filter(route)?;
    let area = viewport(l, route);
    if expanded(route)
        && layout::navigation::back(Rect::new(area.x, area.y, area.w, 48), ui.handedness())
            .contains(x, y)
    {
        return Some(Action::CommunicationRoute(f.route()));
    }
    if !expanded(route) && f == HistoryFilter::Messages && compose(l).contains(x, y) {
        return Some(Action::CommunicationRoute(Route::ComposeMessage));
    }
    if ui.communication_loading() {
        return None;
    }
    if footer(l, false).contains(x, y) {
        return Some(Action::CommunicationHistoryPage(false));
    }
    let page = matching_page(ui, route)?;
    if page.next.is_some() && footer(l, true).contains(x, y) {
        return Some(Action::CommunicationHistoryPage(true));
    }
    if let Some(detail) = mms_detail(ui, route) {
        let content = Rect::new(area.x, area.y + 60, area.w, (area.h - 60).max(0));
        return super::communication_mms::hit(ui, detail, content, x, y);
    }
    if matches!(route, Route::Conversation { .. }) && area.contains(x, y) && page.error.is_none() {
        let mut preceding = 0;
        for entry in page.entries.iter().flatten() {
            let rect = Rect::new(
                area.x,
                area.y + 60 + preceding - ui.communication_scroll_offset(),
                area.w,
                entry_height(entry, area.w),
            );
            preceding += rect.h + 8;
            if matches!(
                entry.kind,
                HistoryKind::IncomingMms | HistoryKind::OutgoingMms
            ) && rect.contains(x, y)
            {
                return Some(Action::CommunicationRoute(Route::HistoryEntry {
                    filter: HistoryFilter::Messages,
                    id: entry.id.value,
                }));
            }
        }
    }
    if expanded(route) || !area.contains(x, y) || page.error.is_some() {
        return None;
    }
    for (i, entry) in page.entries.iter().flatten().enumerate() {
        if row(area, i, ui.communication_scroll_offset()).contains(x, y) {
            return Some(Action::CommunicationRoute(
                if f == HistoryFilter::Messages {
                    Route::Conversation {
                        anchor: entry.id.value,
                    }
                } else {
                    Route::HistoryEntry {
                        filter: f,
                        id: entry.id.value,
                    }
                },
            ));
        }
    }
    None
}

pub(super) fn error_label(error: AppError) -> (&'static str, &'static str) {
    match error {
        AppError::Denied => ("Accès à cet historique refusé", "History access denied"),
        AppError::Locked | AppError::StaleInstance => (
            "Historique verrouillé ou actualisé · rechargez",
            "History locked or changed · refresh",
        ),
        AppError::NotFound => (
            "Cet élément n’est plus disponible",
            "This entry is no longer available",
        ),
        _ => (
            "Historique indisponible · réessayez plus tard",
            "History unavailable",
        ),
    }
}
