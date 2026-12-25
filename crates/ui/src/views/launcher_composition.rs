use super::*;
use crate::launcher_space::LauncherSpace;
use gen_app_contract::communication::Tab;

pub(crate) fn draw(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    draw_layout(c, ui, shell, now, b, ui.launcher_layout(now));
    if ui.search_visible() {
        search::inline(c, ui, shell, now, b);
    }
}
pub(crate) fn draw_position(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
    position: i32,
) {
    draw_layout(
        c,
        ui,
        shell,
        now,
        b,
        crate::launcher_space::LauncherLayout::new(position, 0)
            .with_handedness(ui.handedness())
            .with_search_insertion(if ui.home_search_visible() { 1024 } else { 0 }),
    );
}
pub(crate) fn draw_communication(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
    position: i32,
) {
    draw_layout(
        c,
        ui,
        shell,
        now,
        b,
        crate::launcher_space::LauncherLayout::new(position, 0)
            .with_handedness(ui.handedness())
            .with_communication(1024)
            .with_search_insertion(if ui.home_search_visible() { 1024 } else { 0 }),
    );
}
pub(crate) fn draw_layout(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
    l: crate::launcher_space::LauncherLayout,
) {
    let opacity = c.opacity;
    if ui.modal == Some(Modal::Controls) {
        c.opacity =
            (u16::from(opacity) * u16::from(ui.controls_layout(now).source_alpha()) / 255) as u8;
    }
    draw_layout_impl(c, ui, shell, now, b, l);
    c.opacity = opacity;
}
/// A private Controls underlay is retained before the panel translates/fades
/// launcher content. Rebuilding it halfway through a drag must yield the same
/// source as rebuilding it at the start.
pub(crate) fn draw_controls_source(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    let l = ui.controls_source_layout();
    draw_layout_impl(c, ui, shell, now, b, l);
    if ui.home_search_visible() {
        search::inline_at(c, ui, shell, now, b, ui.search_layout_for(l, now));
    }
}
fn draw_layout_impl(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
    l: crate::launcher_space::LauncherLayout,
) {
    let original_opacity = c.opacity;
    let saved = original_opacity;
    c.opacity = saved;
    let offsets = (c.offset_x, c.offset_y);
    let v = l.communication_progress;
    let clip = c.clip();
    c.clip_content(layout::CONTENT);
    if l.progress > 0 {
        c.opacity = (i32::from(saved) * l.progress / 1024 * (1024 - v) / 1024) as u8;
        Material::Overlay.paint(c, l.rail.inset(4), 24, Some(b), ui.high_contrast);
        c.opacity = saved;
    }
    c.opacity = saved;
    header::launcher_clock(c, ui, l);
    super::notifications::summaries(c, ui, now, b, false);
    c.opacity = (i32::from(c.opacity) * (1024 - l.progress * 3).clamp(0, 1024) / 1024
        * (1024 - v * 3).clamp(0, 1024)
        / 1024) as u8;
    if c.opacity > 0 {
        header::date_at(c, ui, l.date);
    }
    c.opacity = saved;
    if !ui.home_search_visible() {
        Material::Overlay.paint(c, l.search, l.search.w / 2, Some(b), ui.high_contrast);
        let icon = l.search_icon();
        icons::draw(c, ui.home_query_icon(), icon.x, icon.y, icon.w, MINT);
        c.opacity = saved;
    }
    Material::Overlay.paint(c, l.communication, 28, Some(b), ui.high_contrast);
    c.opacity = saved;
    if layout::desktop::ENABLED {
        c.opacity = (i32::from(saved) * (1024 - l.progress) / 1024 * (1024 - v) / 1024) as u8;
        for (applications, icon, name) in [
            (
                false,
                Icon::Activity,
                ui.language().choose("Supervision", "Supervision"),
            ),
            (
                true,
                Icon::Grid,
                ui.language().choose("Applications", "Applications"),
            ),
        ] {
            let r = l.desktop_destination(applications);
            let button = Rect::new(r.x + 16, r.y, 48, 48);
            round_button(c, button, icon, SECONDARY, false);
            centered_fitted(
                c,
                Rect::new(r.x - 8, r.y + 48, r.w + 16, 16),
                name,
                Font::Small,
                SECONDARY,
            );
        }
        c.opacity = saved;
    }
    if v > 0 {
        let weights = ui.communication_tab_weights(now);
        let mut selected = l.communication_tab(0);
        selected.x = (0..3)
            .map(|i| l.communication_tab(i).x * weights[i])
            .sum::<i32>()
            / 1024;
        c.round_rect(selected.inset(3), 22, MINT, (24 * v / 1024) as u8);
    }
    let (drop_alpha, drop_hover) = ui.task_drop_feedback(now);
    if drop_alpha > 0 {
        c.opacity = (i32::from(saved) * drop_hover / 1024 / 5) as u8;
        c.round_rect(l.communication, 28, MINT, 255);
        c.opacity =
            (i32::from(saved) * crate::navigation::reveal(drop_alpha, 256, 1024) / 1024) as u8;
        icons::draw(
            c,
            Icon::Close,
            l.communication.x + (l.communication.w - 26) / 2,
            l.communication.y + (l.communication.h - 26) / 2,
            26,
            if drop_hover > 0 { MINT } else { INK },
        );
        c.opacity = saved;
    }
    let compact = l.progress * (1024 - v) / 1024;
    for (i, icon) in [Icon::People, Icon::Message, Icon::Call]
        .into_iter()
        .enumerate()
    {
        let r = l.communication_tab(i);
        c.opacity = if i == 0 {
            saved
        } else {
            (i32::from(saved) * (1024 - compact) / 1024) as u8
        };
        c.opacity = (i32::from(c.opacity) * (1024 - drop_alpha) / 1024) as u8;
        let glyph = l.communication_icon(i, drop_alpha);
        icons::draw(
            c,
            icon,
            glyph.x,
            glyph.y,
            glyph.w,
            if Tab::ALL[i] == ui.communication.tab && v > 0 {
                MINT
            } else {
                INK
            },
        );
        c.opacity = (i32::from(saved) * v / 1024) as u8;
        c.centered(
            Rect::new(r.x, r.y + 32, r.w, 18),
            ui.tr(Tab::ALL[i].label()),
            Font::Small,
            SECONDARY,
        );
    }
    c.opacity = saved;
    let tasks_alpha = ui.open_tasks_opacity(l);
    if tasks_alpha > 0 {
        c.opacity = (u16::from(saved) * u16::from(tasks_alpha) / 255) as u8;
        open_tasks::draw_layout(c, ui, now, l, b);
        c.opacity = saved;
    }
    if l.progress > 0 || v > 0 {
        c.opacity = (i32::from(saved) * l.progress / 1024 * (1024 - v) / 1024) as u8;
        let delta = (1024 - l.progress) * l.content.w / 1024;
        c.offset_x += l
            .handedness
            .direction(if l.space == LauncherSpace::Applications {
                delta
            } else {
                -delta
            });
        c.offset_y -= v * l.content.h / 1024;
        c.clip_content(if l.space == LauncherSpace::Applications {
            crate::library_layout::content_bounds(l)
        } else {
            l.content
        });
        match l.space {
            LauncherSpace::Applications => library::draw(c, ui, l, b, now),
            LauncherSpace::Widgets => widgets::widgets(c, ui, shell, now, b, l),
            LauncherSpace::Home => {}
        }
        c.offset_x = offsets.0;
        c.offset_y = offsets.1;
    }
    c.opacity = saved;
    c.set_clip(clip);
    if l.space == LauncherSpace::Applications && v == 0 {
        library::group(c, ui, b, now);
    }
    if v > 0 {
        c.opacity = (i32::from(saved) * crate::launcher_space::reveal(v, 128, 896) / 1024) as u8;
        communication::workspace(c, ui, l, now, b);
    }
    c.opacity = original_opacity;
}

pub(crate) fn hit(ui: &UiState, x: i32, y: i32, now: u64) -> Option<Action> {
    let l = ui.launcher_layout(now);
    if layout::desktop::ENABLED && l.progress == 0 && l.communication_progress == 0 {
        for (applications, screen) in [(false, Screen::Widgets), (true, Screen::Applications)] {
            if l.desktop_destination(applications).contains(x, y) {
                return Some(Action::Navigate(screen));
            }
        }
    }
    if !ui.home_search_visible() && l.search.contains(x, y) {
        return Some(Action::Search);
    }
    if let Some(app) = ui.open_task_hit(x, y, now) {
        return Some(Action::ResumeTask(app));
    }
    if l.communication.contains(x, y) {
        let i = if l.progress < 700 {
            (0..3)
                .find(|&i| l.communication_tab(i).contains(x, y))
                .unwrap_or(1)
        } else {
            0
        };
        return Some(Action::Communication(Tab::ALL[i]));
    }
    match ui.screen {
        Screen::Applications => {
            if let Some(action) = library::hit(ui, l, x, y, now) {
                return Some(action);
            }
        }
        Screen::Widgets => {
            if let Some(action) = ui.widget_hit(x, y, now) {
                return Some(action);
            }
        }
        _ => {}
    }
    if l.progress > 0 && l.rail.contains(x, y) {
        return Some(Action::CenterHome);
    }
    None
}
