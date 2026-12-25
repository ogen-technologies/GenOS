//! One launcher composition, with bounded read projections and native app mounts.
use super::*;
use crate::launcher_space::LauncherLayout;
use gen_app_contract::{
    AppError,
    communication::{CallFilter, CallsPage, ComposeTarget, ContactId, Route, Tab},
};

pub(crate) fn draw(c: &mut Canvas<'_>, ui: &UiState, now: u64, b: crate::Backdrop<'_>) {
    workspace(
        c,
        ui,
        LauncherLayout::new(1024, 0)
            .with_handedness(ui.handedness())
            .with_communication(1024),
        now,
        b,
    );
}
pub(crate) fn workspace(
    c: &mut Canvas<'_>,
    ui: &UiState,
    l: LauncherLayout,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    let (clip, x, y, source_alpha) = (c.clip(), c.offset_x, c.offset_y, c.opacity);
    c.clip_content(layout::CONTENT);
    let title = l.communication_title();
    c.opacity = (i32::from(source_alpha)
        * crate::launcher_space::reveal(l.communication_progress, 384, 896)
        / 1024) as u8;
    c.text(
        title.x,
        title.y,
        ui.tr("Communication"),
        Font::Label,
        SECONDARY,
    );
    c.opacity = source_alpha;
    let search = if ui.home_search_visible() {
        l.search_progress
    } else {
        0
    };
    if search >= 1024 {
        c.set_clip(clip);
        return;
    }
    let alpha = (i32::from(source_alpha) * (1024 - search) / 1024) as u8;
    c.opacity = alpha;
    let body = l.communication_body();
    c.offset_y += l.communication_content_offset();
    c.clip_content(body);
    let body_clip = c.clip();
    let content_y = c.offset_y;
    let mut calls_weight = 0;
    let mut history_weight = 0;
    if let Some(motion) = ui.communication.motion.filter(|m| m.active(now)) {
        for layer in motion
            .layers(now)
            .into_iter()
            .flatten()
            .filter(|l| l.weight > 0)
        {
            calls_weight += if layer.route.tab() == Tab::Calls {
                layer.weight
            } else {
                0
            };
            history_weight += if matches!(
                layer.route,
                Route::Calls(CallsPage::History(_))
                    | Route::HistoryEntry {
                        filter: gen_app_contract::communication::HistoryFilter::Calls(_),
                        ..
                    }
            ) {
                layer.weight
            } else {
                0
            };
            c.offset_y = content_y;
            c.set_clip(body_clip);
            // Calls navigation is stationary; only its content participates in
            // the shared in-place fade/lift, including native scene mounts.
            if layer.route.tab() == Tab::Calls {
                let top = body.y
                    + if matches!(
                        layer.route,
                        Route::Calls(CallsPage::History(_))
                            | Route::HistoryEntry {
                                filter: gen_app_contract::communication::HistoryFilter::Calls(_),
                                ..
                            }
                    ) {
                        108
                    } else {
                        48
                    };
                c.clip_content(Rect::new(
                    body.x,
                    top,
                    body.w,
                    (body.y + body.h - top).max(0),
                ));
            }
            c.offset_y = content_y + layer.y;
            c.opacity = (i32::from(alpha) * layer.weight / 1024) as u8;
            content(c, ui, layer.route, l, now, b, false);
        }
    } else {
        calls_weight = if ui.communication.route.tab() == Tab::Calls {
            1024
        } else {
            0
        };
        history_weight = if matches!(
            ui.communication.route,
            Route::Calls(CallsPage::History(_))
                | Route::HistoryEntry {
                    filter: gen_app_contract::communication::HistoryFilter::Calls(_),
                    ..
                }
        ) {
            1024
        } else {
            0
        };
        content(c, ui, ui.communication.route, l, now, b, true);
    }
    c.offset_y = content_y;
    c.set_clip(body_clip);
    calls_navigation(
        c,
        ui,
        l,
        b,
        (i32::from(alpha) * calls_weight / 1024) as u8,
        (i32::from(alpha) * history_weight / 1024) as u8,
    );
    c.set_clip(clip);
    c.offset_x = x;
    c.offset_y = y;
    c.opacity = source_alpha;
    super::keyboard::keyboard(c, ui, now, b);
}

fn calls_navigation(
    c: &mut Canvas<'_>,
    ui: &UiState,
    l: LauncherLayout,
    b: crate::Backdrop<'_>,
    alpha: u8,
    history_alpha: u8,
) {
    if alpha == 0 {
        return;
    }
    c.opacity = alpha;
    let page = match ui.communication.route {
        Route::Calls(page) => Some(page),
        Route::HistoryEntry {
            filter: gen_app_contract::communication::HistoryFilter::Calls(filter),
            ..
        } => Some(CallsPage::History(filter)),
        _ => None,
    };
    let first = l.communication_call_tab(0);
    Material::Inset.paint(
        c,
        Rect::new(
            l.communication_body().x + 24,
            first.y,
            l.communication_body().w - 48,
            first.h,
        ),
        22,
        Some(b),
        ui.high_contrast,
    );
    for (i, label) in ["Numérotation", "Historique", "Vocal"]
        .into_iter()
        .enumerate()
    {
        let r = l.communication_call_tab(i);
        let selected = matches!(
            (i, page),
            (0, Some(CallsPage::Dialer))
                | (1, Some(CallsPage::History(_)))
                | (2, Some(CallsPage::Voicemail))
        );
        if selected {
            c.round_rect(r.inset(2), 18, MINT, 20);
        }
        c.centered(
            r,
            ui.tr(label),
            Font::Small,
            if selected { MINT } else { SECONDARY },
        );
    }
    if history_alpha > 0 {
        c.opacity = history_alpha;
        for (i, label) in ["Tous", "Manqués"].into_iter().enumerate() {
            let r = l.communication_history_filter(i);
            Material::Control.paint(c, r, 22, Some(b), ui.high_contrast);
            c.centered(
                r,
                ui.tr(label),
                Font::Label,
                if (i == 0 && page == Some(CallsPage::History(CallFilter::All)))
                    || (i == 1 && page == Some(CallsPage::History(CallFilter::Missed)))
                {
                    MINT
                } else {
                    SECONDARY
                },
            );
        }
    }
}
fn content(
    c: &mut Canvas<'_>,
    ui: &UiState,
    route: Route,
    l: LauncherLayout,
    now: u64,
    b: crate::Backdrop<'_>,
    interactive: bool,
) {
    let body = l.communication_body();
    let projection = &ui.communication.projection;
    if super::communication_history::filter(route).is_some() {
        super::communication_history::draw(c, ui, route, l, now, b);
        return;
    }
    if let Route::Calls(page) = route
        && page != CallsPage::Dialer
    {
        let heading = if page == CallsPage::Voicemail {
            "Messagerie vocale"
        } else {
            "Historique des appels"
        };
        empty_state(
            c,
            ui,
            Rect::new(body.x + 24, body.y + 126, 432, (body.h - 146).max(0)),
            if page == CallsPage::Voicemail {
                Icon::Mic
            } else {
                Icon::Call
            },
            heading,
            "Fonction indisponible sur cet appareil",
            b,
        );
        return;
    }
    if route.owner().is_some() {
        if ui.communication.app_failed && route == ui.communication.route {
            centered_fitted(
                c,
                ui.communication_app_area_for(route, now),
                ui.tr("Application indisponible"),
                Font::Body,
                SECONDARY,
            );
        } else {
            let clip = c.clip();
            c.clip_content(ui.communication_app_area_for(route, now));
            super::application::embedded(c, ui, route, now, b, interactive);
            c.set_clip(clip);
        }
        return;
    }
    if !projection.available || route.tab() == Tab::Contacts && projection.contacts_error.is_some()
    {
        paragraph(
            c,
            Rect::new(body.x + 24, body.y + 26, 432, 90),
            ui.tr(error_label(projection.error.or(projection.contacts_error))),
            Font::Label,
            SECONDARY,
        );
    } else {
        match route {
            Route::Contact(id) => {
                if let Some(contact) = projection
                    .contacts
                    .iter()
                    .flatten()
                    .find(|v| v.id == id.get())
                {
                    let heading = layout::navigation::title(
                        Rect::new(body.x + 24, body.y, 432, 48),
                        ui.handedness(),
                    );
                    fitted(
                        c,
                        heading.x,
                        body.y + 10,
                        heading.w,
                        contact.name.as_str(),
                        Font::Title,
                        INK,
                    );
                    Material::Card.paint(
                        c,
                        Rect::new(body.x + 24, body.y + 64, 432, 232),
                        28,
                        Some(b),
                        ui.high_contrast,
                    );
                    icons::draw(c, Icon::People, body.x + 224, body.y + 84, 32, MINT);
                    centered_fitted(
                        c,
                        Rect::new(body.x + 40, body.y + 132, 400, 36),
                        contact.number.as_str(),
                        Font::Body,
                        SECONDARY,
                    );
                    for (i, (icon, color)) in [
                        (Icon::Back, SECONDARY),
                        (Icon::Star, if contact.favorite { MINT } else { MUTED }),
                        (Icon::Call, MINT),
                        (Icon::Message, MINT),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        round_button(c, l.communication_contact_action(i), icon, color, false);
                        if i > 0 {
                            let r = l.communication_contact_action(i);
                            centered_fitted(
                                c,
                                Rect::new(r.x - 28, r.y + r.h + 8, r.w + 56, 20),
                                ui.tr(["Favori", "Appeler", "Message"][i - 1]),
                                Font::Small,
                                SECONDARY,
                            );
                        }
                    }
                }
            }
            Route::Contacts => {
                let mut row = 0;
                for favorite in [true, false] {
                    for contact in projection
                        .contacts
                        .iter()
                        .flatten()
                        .filter(|v| v.favorite == favorite)
                    {
                        let r = l.communication_contact(row);
                        Material::Card.paint(c, r, 22, Some(b), ui.high_contrast);
                        let name = l.communication_contact_name(row);
                        let favorite_target = l.communication_contact_favorite(row);
                        fitted(
                            c,
                            name.x,
                            name.y,
                            name.w,
                            contact.name.as_str(),
                            Font::Label,
                            INK,
                        );
                        fitted(
                            c,
                            r.x + 14,
                            r.y + 54,
                            r.w - 28,
                            contact.number.as_str(),
                            Font::Small,
                            SECONDARY,
                        );
                        icons::draw(
                            c,
                            Icon::Star,
                            favorite_target.x + 14,
                            favorite_target.y + 16,
                            20,
                            if favorite { MINT } else { MUTED },
                        );
                        row += 1;
                    }
                }
                if row == 0 {
                    empty_state(
                        c,
                        ui,
                        Rect::new(body.x + 24, body.y, 432, (body.h - 92).max(0)),
                        Icon::People,
                        "Votre carnet est vide",
                        "Retrouvez ici vos contacts et vos favoris",
                        b,
                    );
                }
            }
            _ => {}
        }
    }
    let action = l.communication_action();
    Material::Control.paint(c, action, 24, Some(b), ui.high_contrast);
    c.round_rect(action.inset(1), 23, MINT, 12);
    c.centered(
        action,
        ui.tr(if route.tab() == Tab::Contacts {
            "Gérer les contacts"
        } else if projection.draft.is_empty() && projection.recipient.is_empty() {
            "Nouveau message"
        } else {
            "Reprendre le brouillon"
        }),
        Font::Label,
        INK,
    );
}

/// Bounded empty states share the same spacing, icon and material. No fake
/// conversations/history are introduced when the native transport is absent.
fn empty_state(
    c: &mut Canvas<'_>,
    ui: &UiState,
    area: Rect,
    icon: Icon,
    title: &str,
    detail: &str,
    b: crate::Backdrop<'_>,
) {
    let height = area.h.min(248);
    if height < 120 {
        return;
    }
    let card = Rect::new(area.x, area.y, area.w, height);
    Material::Card.paint(c, card, 28, Some(b), ui.high_contrast);
    let x = card.x + card.w / 2;
    c.circle(x, card.y + 54, 30, MINT, 14);
    icons::draw(c, icon, x - 16, card.y + 38, 32, MINT);
    centered_fitted(
        c,
        Rect::new(card.x + 16, card.y + 104, card.w - 32, 36),
        ui.tr(title),
        Font::Title,
        INK,
    );
    paragraph(
        c,
        Rect::new(
            card.x + 24,
            card.y + 156,
            card.w - 48,
            (card.h - 172).max(0),
        ),
        ui.tr(detail),
        Font::Label,
        SECONDARY,
    );
}
fn error_label(error: Option<AppError>) -> &'static str {
    match error {
        None => "Chargement des données locales…",
        Some(AppError::Denied) => "Accès aux contacts refusé dans Confidentialité",
        Some(AppError::Locked | AppError::StaleInstance) => "Données locales verrouillées",
        Some(AppError::AccountRequired) => "Un compte OGEN est requis",
        Some(AppError::NotFound) => "Ce contact n’est plus disponible",
        Some(AppError::Invalid) => "Données locales invalides",
        Some(_) => "Données locales indisponibles",
    }
}

pub(crate) fn hit(ui: &UiState, x: i32, y: i32, now: u64) -> Option<Action> {
    let l = ui.launcher_layout(now);
    if l.communication_progress == 0 {
        return None;
    }
    if l.communication_close.contains(x, y) {
        return Some(Action::DismissCommunication);
    }
    if l.search.contains(x, y) {
        return Some(Action::Search);
    }
    for (i, tab) in Tab::ALL.into_iter().enumerate() {
        if l.communication_tab(i).contains(x, y) {
            return Some(Action::Communication(tab));
        }
    }
    if !layout::CONTENT.contains(x, y) {
        return None;
    }
    let y = y - l.communication_content_offset();
    let body = l.communication_body();
    if !body.contains(x, y) {
        return None;
    }
    let calls_page = match ui.communication.route {
        Route::Calls(page) => Some(page),
        Route::HistoryEntry {
            filter: gen_app_contract::communication::HistoryFilter::Calls(filter),
            ..
        } => Some(CallsPage::History(filter)),
        _ => None,
    };
    if let Some(page) = calls_page {
        for (i, next) in [
            CallsPage::Dialer,
            CallsPage::History(CallFilter::All),
            CallsPage::Voicemail,
        ]
        .into_iter()
        .enumerate()
        {
            if l.communication_call_tab(i).contains(x, y) {
                return Some(Action::CommunicationRoute(Route::Calls(next)));
            }
        }
        if matches!(page, CallsPage::History(_)) {
            for (i, filter) in [CallFilter::All, CallFilter::Missed]
                .into_iter()
                .enumerate()
            {
                if l.communication_history_filter(i).contains(x, y) {
                    return Some(Action::CommunicationRoute(Route::Calls(
                        CallsPage::History(filter),
                    )));
                }
            }
        }
    }
    // Stationary tab targets stay usable during rapid changes. Content cannot
    // activate an outgoing identity before the new route has settled.
    if ui.communication.motion.is_some_and(|m| m.active(now)) {
        return None;
    }
    if let Some(tab) = ui.communication.route.owner() {
        if ui.communication.app_failed {
            return None;
        }
        return layout::application::hit(ui, tab.application(), x, y, now);
    }
    if super::communication_history::filter(ui.communication.route).is_some() {
        return super::communication_history::hit(ui, l, x, y, now);
    }
    if ui.communication.tab == Tab::Calls {
        return None;
    }
    if l.communication_action().contains(x, y) {
        return Some(Action::CommunicationRoute(Route::native(
            ui.communication.tab,
        )));
    }
    if let Route::Contact(id) = ui.communication.route {
        let contact = ui
            .communication
            .projection
            .contacts
            .iter()
            .flatten()
            .find(|c| c.id == id.get())?;
        if l.communication_contact_action(0).contains(x, y) {
            return Some(Action::Communication(Tab::Contacts));
        }
        if l.communication_contact_action(1).contains(x, y) {
            return Some(Action::CommunicationFavorite(contact.id, !contact.favorite));
        }
        for (index, target) in [(2, ComposeTarget::Phone), (3, ComposeTarget::Message)] {
            if l.communication_contact_action(index).contains(x, y) {
                return Some(Action::CommunicationPrepare(id, target));
            }
        }
    } else if ui.communication.route == Route::Contacts {
        let mut row = 0;
        for favorite in [true, false] {
            for contact in ui
                .communication
                .projection
                .contacts
                .iter()
                .flatten()
                .filter(|v| v.favorite == favorite)
            {
                let r = l.communication_contact(row);
                if r.contains(x, y) {
                    ContactId::new(contact.id)?;
                    return Some(if l.communication_contact_favorite(row).contains(x, y) {
                        Action::CommunicationFavorite(contact.id, !contact.favorite)
                    } else {
                        Action::CommunicationContact(contact.id)
                    });
                }
                row += 1;
            }
        }
    }
    None
}
