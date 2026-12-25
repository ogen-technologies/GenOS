use super::*;
pub(super) fn widgets(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
    l: crate::launcher_space::LauncherLayout,
) {
    let opacity = c.opacity;
    let editing = ui.editing() && !ui.home_search_visible();
    if ui.home_search_visible()
        && (0..gen_desktop::widgets::tags::COMPLETIONS).any(|i| {
            ui.widget_tag_suggestion(i, crate::search_layout::TagScope::Search)
                .is_some()
        })
    {
        c.opacity =
            (i32::from(opacity) * (1024 - ui.search_layout_for(l, now).expansion) / 1024) as u8;
    }
    fitted(
        c,
        l.content.x,
        l.content.y + 12,
        l.content.w - if editing { 172 } else { 0 },
        "Supervision",
        Font::Heading,
        INK,
    );
    c.opacity = opacity;
    if editing {
        let r = layout::widgets::done(l);
        Material::Control.paint(c, r, 22, None, ui.high_contrast);
        centered_fitted(c, r, ui.tr("Terminé"), Font::Label, INK);
        round_button(c, layout::widgets::add(l), Icon::Plus, MINT, false);
    }
    if ui.search_replaces_content() {
        c.opacity = (i32::from(opacity) * (1024 - ui.search_layout(now).progress) / 1024) as u8;
    }
    let viewport = l.widgets_viewport();
    let scroll = ui
        .search_source_scroll()
        .unwrap_or(ui.widget_scroll_offset());
    let clip = c.clip();
    c.clip_content(viewport);
    let plan = ui.widget_plan();
    let dragged = ui.drag.and_then(|d| match d.item {
        DragItem::Widget(i) => Some(i),
        _ => None,
    });
    if let Some(slot) = dragged
        && let Some(w) = plan.items[slot]
    {
        let cell = layout::widgets::cells(&plan)[slot];
        c.round_rect(l.widget_sized(cell, w.span, w.height, scroll), 24, MINT, 25);
    }
    // A stack owns one stationary glass surface. Only its contents slide;
    // drawing rounded glass twice would introduce a dark seam mid-gesture.
    for slot in 0..gen_desktop::widgets::CAPACITY {
        if ui.widget_stack_front(slot)
            && dragged != Some(slot)
            && let Some(r) = ui.widget_rect(slot, now)
            && r.intersection(viewport).h > 0
        {
            glass(c, r, b, ui.high_contrast);
            if ui.widget_group_target() == plan.leader(slot) {
                c.round_rect(r.inset(3), 21, MINT, 35);
            }
        }
    }
    for (index, w) in plan.items.iter().enumerate() {
        let Some(w) = w else {
            continue;
        };
        let Some((dx, alpha)) = ui.widget_stack_pose(index, now) else {
            continue;
        };
        if dragged == Some(index) {
            continue;
        }
        let Some(r) = ui.widget_rect(index, now) else {
            continue;
        };
        if r.y + r.h <= viewport.y || r.y >= viewport.y + viewport.h {
            continue;
        }
        crate::materials::edit_lift(c, r, 24, ui.edit_elevation(index as u32, now));
        let card_clip = c.clip();
        c.clip_content(r);
        let card_opacity = c.opacity;
        c.opacity = (u16::from(card_opacity) * u16::from(alpha) / 255) as u8;
        let mut content = r;
        content.x += dx;
        widget(c, ui, shell, w, content, now, b, editing, false);
        c.opacity = card_opacity;
        c.set_clip(card_clip);
        let count = ui.widget_stack_members(index);
        if count > 1 && ui.widget_stack_front(index) {
            for dot in 0..count {
                c.round_rect(
                    Rect::new(
                        r.x + r.w / 2 - count as i32 * 4 + dot as i32 * 8,
                        r.y + r.h - 9,
                        4,
                        4,
                    ),
                    2,
                    if ui.widget_plan().members(index).nth(dot) == Some(index) {
                        MINT
                    } else {
                        MUTED
                    },
                    220,
                );
            }
        }
        if editing {
            let button = layout::widgets::remove(r, l.handedness);
            let face = button.inset(5);
            Material::Control.paint(c, face, face.w / 2, None, ui.high_contrast);
            c.round_rect(Rect::new(button.x + 15, button.y + 21, 14, 2), 1, INK, 255);
            if ui.widget_stack_front(index) {
                resize_handle(
                    c,
                    layout::widgets::resize(r),
                    ui.pressed(Action::ResizeWidget(index)),
                    ui.high_contrast,
                );
            }
        }
    }
    c.set_clip(clip);
    if let Some(slot) = dragged
        && let Some(w) = plan.items[slot]
        && let Some(r) = ui.widget_rect(slot, now)
    {
        if c.graphics_mode().optics() {
            c.shadow(r, 24, 6, 40);
        }
        widget(c, ui, shell, &w, r, now, b, editing, true);
        resize_handle(
            c,
            layout::widgets::resize(r),
            ui.widget_resizing(),
            ui.high_contrast,
        );
    }
    c.set_clip(clip);
    let max = ui.widget_scroll_max();
    let alpha = ui.widget_scrollbar_alpha(now);
    if max > 0 && alpha > 0 {
        let height = (viewport.h * viewport.h / (viewport.h + max)).max(24);
        let y = viewport.y + scroll * (viewport.h - height) / max;
        c.round_rect(
            Rect::new(
                if l.handedness.mirrored() {
                    viewport.x
                } else {
                    viewport.x + viewport.w - 3
                },
                y,
                3,
                height,
            ),
            1,
            SECONDARY,
            alpha,
        );
    }
    c.opacity = opacity;
}

pub(super) fn preview(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    w: &gen_desktop::widgets::Widget,
    r: Rect,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    widget(c, ui, shell, w, r, now, b, false, true);
}

#[allow(clippy::too_many_arguments)]
fn widget(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    w: &gen_desktop::widgets::Widget,
    r: Rect,
    now: u64,
    b: crate::Backdrop<'_>,
    editing: bool,
    surface: bool,
) {
    if surface {
        glass(c, r, b, ui.high_contrast);
    }
    let color = accent(w.accent);
    let small = r.h < 120 || r.w < 120;
    let pad = if small { 10 } else { 16 };
    let top = r.y + if small { 10 } else { 16 };
    let icon = if small { 16 } else { 22 };
    let leading = if editing && ui.handedness().mirrored() {
        28
    } else {
        0
    };
    icons::draw(
        c,
        field_icon(w.field),
        r.x + pad + leading,
        top,
        icon,
        color,
    );
    if r.w >= 130 {
        fitted(
            c,
            r.x + pad + icon + 8 + leading,
            top + 2,
            r.w - 2 * pad - icon - 8 - if editing { 32 } else { 0 },
            shell.field_owner_name(w.field),
            Font::Small,
            MUTED,
        );
    }
    let content = Rect::new(
        r.x + pad,
        r.y + if small { 31 } else { 48 },
        r.w - 2 * pad,
        if small { 23 } else { 48 },
    );
    match shell.widget_value(w.field, now / 1000) {
        Ok(Value::Number(value)) => {
            if w.field == Field::Uptime {
                metric(
                    c,
                    content,
                    format_args!("{:02}:{:02}", value / 60, value % 60),
                    color,
                );
            } else {
                metric(c, content, format_args!("{value}"), color);
            }
            if w.presentation == Presentation::Gauge && !small {
                let width = (i64::from(r.w - 2 * pad) * value.clamp(0, 100) / 100) as i32;
                c.round_rect(
                    Rect::new(r.x + pad, r.y + r.h - 44, r.w - 2 * pad, 4),
                    2,
                    MUTED,
                    35,
                );
                c.round_rect(
                    Rect::new(r.x + pad, r.y + r.h - 44, width, 4),
                    2,
                    color,
                    220,
                );
            }
        }
        Ok(Value::Text(text)) => paragraph(
            c,
            content,
            text.as_str(),
            if small { Font::Small } else { Font::Caption },
            INK,
        ),
        Ok(Value::Flag(value)) => fitted(
            c,
            content.x,
            content.y,
            content.w,
            if value { ui.tr("Oui") } else { ui.tr("Non") },
            Font::Label,
            color,
        ),
        Err(error) => fitted(
            c,
            content.x,
            content.y,
            content.w,
            match error {
                DataError::Locked => ui.tr("Session fermée"),
                DataError::NotShared => ui.tr("Donnée privée"),
                DataError::Expired => ui.tr("À actualiser"),
                DataError::ClockRollback => ui.tr("Horloge invalide"),
                _ => ui.tr("Aucune donnée"),
            },
            Font::Small,
            MUTED,
        ),
    }
    if r.h >= 70 {
        fitted(
            c,
            r.x + pad,
            r.y + r.h - 26,
            r.w - 2 * pad - if editing { 30 } else { 0 },
            shell.field_name(w.field),
            Font::Small,
            SECONDARY,
        );
    }
}
