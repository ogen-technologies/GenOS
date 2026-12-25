//! Gen-UIX app viewport, independent of the application that supplied its scene.
use super::*;
use gen_app_contract::scene::{AppScene, Node, NodeKind, style::Symbol};
mod input;
mod nodes;

struct Presentation<'a> {
    ui: &'a UiState,
    app: AppId,
    now: u64,
    backdrop: Option<crate::Backdrop<'a>>,
    /// Previews suppress interaction/carets, never typography or layout.
    preview: bool,
    accent: u32,
    text_cache: Option<&'a crate::application_cache::TextCache>,
}
impl Presentation<'_> {
    fn metrics(&self, node: &Node, font: Font) -> Option<&crate::application_cache::Metrics> {
        self.text_cache?.get(node.id).filter(|m| m.font == font)
    }
    fn symbol(&self, c: &mut Canvas<'_>, value: u16, r: Rect, color: u32) {
        let Ok(symbol) = Symbol::from_raw(value & 255) else {
            return;
        };
        let icon = match symbol {
            Symbol::Phone => Icon::Call,
            Symbol::Person => Icon::People,
            Symbol::Message => Icon::Message,
            Symbol::Camera => Icon::Camera,
            Symbol::Note => Icon::Note,
            Symbol::Compass => Icon::Compass,
            Symbol::Plus => Icon::Plus,
            Symbol::Back => Icon::Back,
            Symbol::Check => Icon::Check,
            Symbol::Trash => Icon::Trash,
            Symbol::Send => Icon::Send,
            Symbol::Erase => Icon::Backspace,
            Symbol::Lock => Icon::Lock,
            Symbol::Arrow => Icon::Arrow,
            Symbol::Locate => Icon::Pin,
            Symbol::SwitchCamera => Icon::Refresh,
            Symbol::Search => Icon::Search,
        };
        let size = r.w.min(r.h);
        icons::draw(
            c,
            icon,
            r.x + (r.w - size) / 2,
            r.y + (r.h - size) / 2,
            size,
            color,
        );
    }
    fn tone(&self, value: u16) -> u32 {
        match value >> 8 {
            1 => SECONDARY,
            2 => RED,
            _ => self.accent,
        }
    }
    fn node(&self, c: &mut Canvas<'_>, node: &Node, rect: Rect) {
        let clip = c.clip();
        c.clip_content(rect);
        if c.clip().w > 0 && c.clip().h > 0 {
            nodes::draw(c, self, node, rect);
        }
        c.set_clip(clip);
    }
}
pub(super) fn window(c: &mut Canvas<'_>, ui: &UiState, id: AppId, now: u64) {
    if id == AppId::Terminal {
        super::terminal::draw(c, ui, now, true);
        super::keyboard::on_surface(c, ui, now, None);
        return;
    }
    if let Some(scene) = ui.app_scene.as_ref()
        && let Some((from, to, style)) = ui.native_routes.layers(id, scene, now, ui.handedness())
    {
        // Routes move below the fixed system header. Supply the same canvas
        // behind their clips and fades, including the header, without a snapshot.
        Material::Window.paint(c, layout::CANVAS, 0, None, ui.high_contrast);
        let (clip, x, y, opacity) = (c.clip(), c.offset_x, c.offset_y, c.opacity);
        for (scene, layer) in [(from, style.from), (to, style.to)] {
            if layer.clip.w == 0 || layer.alpha == 0 {
                continue;
            }
            c.set_clip(clip.intersection(layer.clip));
            c.offset_x = x + layer.x;
            c.opacity = (u16::from(opacity) * u16::from(layer.alpha) / 255) as u8;
            window_scene(c, ui, id, Some(scene), now, false);
        }
        c.set_clip(clip);
        c.offset_x = x;
        c.offset_y = y;
        c.opacity = opacity;
    } else {
        window_scene(c, ui, id, ui.app_scene.as_ref(), now, true);
    }
    super::keyboard::on_surface(c, ui, now, None);
}

/// The host provides the slot and chrome; nodes use the ordinary app painter.
pub(crate) fn embedded(
    c: &mut Canvas<'_>,
    ui: &UiState,
    route: gen_app_contract::communication::Route,
    now: u64,
    b: crate::Backdrop<'_>,
    interactive: bool,
) {
    let Some(tab) = route.owner() else { return };
    let id = tab.application();
    let current = route == ui.communication.route;
    let scene = if current {
        ui.app_scene.as_ref()
    } else {
        ui.workspace.preview(id)
    };
    let area = ui.communication_scene_layout(route, scene, now);
    if interactive
        && current
        && let Some(scene) = scene
        && let Some((from, to, style)) = ui.native_routes.layers(id, scene, now, ui.handedness())
    {
        let (clip, x, opacity) = (c.clip(), c.offset_x, c.opacity);
        for (scene, layer) in [(from, style.from), (to, style.to)] {
            c.set_clip(clip.intersection(layer.clip));
            c.offset_x = x + layer.x;
            c.opacity = (u16::from(opacity) * u16::from(layer.alpha) / 255) as u8;
            let area = ui.communication_scene_layout(route, Some(scene), now);
            embedded_header(c, ui, id, area);
            content_scene(c, ui, id, Some(scene), area, now, Some(b), false);
        }
        c.set_clip(clip);
        c.offset_x = x;
        c.opacity = opacity;
    } else {
        embedded_header(c, ui, id, area);
        content_scene(c, ui, id, scene, area, now, Some(b), interactive && current);
    }
}

fn embedded_header(
    c: &mut Canvas<'_>,
    ui: &UiState,
    id: AppId,
    area: layout::application::AppLayout,
) {
    if let Some(bar) = area.titlebar {
        let title = layout::navigation::title(
            Rect::new(24, bar.y + 4, crate::WIDTH as i32 - 48, 44),
            ui.handedness(),
        );
        fitted(
            c,
            title.x,
            title.y + 10,
            title.w,
            ui.app_label(id),
            Font::Label,
            INK,
        );
        if let Some(back) = area.close(ui.handedness()) {
            back_button(c, back, ui.pressed(Action::Close));
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn window_scene(
    c: &mut Canvas<'_>,
    ui: &UiState,
    id: AppId,
    scene: Option<&AppScene>,
    now: u64,
    interactive: bool,
) {
    let clip = c.clip();
    c.clip_content(layout::CANVAS);
    Material::Window.paint(c, layout::CANVAS, 0, None, ui.high_contrast);
    c.set_clip(clip);
    let layout = layout::application::AppLayout::immersive(scene);
    if let Some(bar) = layout.titlebar {
        let title = layout::navigation::title(
            Rect::new(bar.x + 24, bar.y + 4, (bar.w - 48).max(0), 44),
            ui.handedness(),
        );
        application_icon(
            c,
            ui,
            Rect::new(title.x, bar.y + 8, 36, 36),
            id,
            false,
            None,
        );
        fitted(
            c,
            title.x + 52,
            bar.y + 16,
            title.w - 52,
            ui.app_label(id),
            Font::Label,
            INK,
        );
        if let Some(close) = layout.close(ui.handedness()) {
            round_button(
                c,
                close,
                if scene.is_some_and(|s| s.chrome.can_go_back) {
                    Icon::Back
                } else {
                    Icon::Close
                },
                SECONDARY,
                false,
            );
        }
    }
    content_scene(c, ui, id, scene, layout, now, None, interactive);
}

#[allow(clippy::too_many_arguments)]
fn content_scene(
    c: &mut Canvas<'_>,
    ui: &UiState,
    id: AppId,
    scene: Option<&AppScene>,
    layout: layout::application::AppLayout,
    now: u64,
    backdrop: Option<crate::Backdrop<'_>>,
    interactive: bool,
) {
    let clip = c.clip();
    let area = Rect::new(
        layout.content.x,
        layout.content.y,
        layout.content.w,
        (if interactive {
            ui.application_bottom(now)
        } else {
            layout.content.y + layout.content.h
        } - layout.content.y)
            .max(0),
    );
    c.clip_content(area);
    let presentation = Presentation {
        ui,
        app: id,
        now,
        backdrop,
        preview: !interactive,
        text_cache: (scene.is_some_and(|s| {
            ui.app_scene
                .as_ref()
                .is_some_and(|current| core::ptr::eq(s, current))
                || (ui.window_mode() == gen_desktop::windows::Mode::Windowed
                    && ui
                        .workspace
                        .preview(id)
                        .is_some_and(|current| core::ptr::eq(s, current)))
        }))
        .then_some(ui.presentation_text(id)),
        accent: crate::app_icons::Identity::resolve(
            id,
            ui.catalog_item(id).map_or(MINT, |app| app.color),
        )
        .accent(),
    };
    if let Some(scene) = scene {
        let offset = if interactive {
            ui.application_offset(now)
        } else if ui.window_mode() == gen_desktop::windows::Mode::Windowed {
            ui.desktop_content_offset(id, Some(scene))
        } else if ui.modal == Some(Modal::Communication) {
            -ui.native_routes.scroll(id, scene.navigation.route)
        } else {
            0
        };
        for node in ui.scene_nodes(id, scene) {
            presentation.node(c, node, layout.rect(node, offset));
        }
        if interactive
            && ui.window_mode() == gen_desktop::windows::Mode::Windowed
            && let Some((_, r)) = ui.desktop_keyboard_target()
        {
            // Native keyboard focus uses the same public bounds as activation.
            c.stroke_line(
                ((r.x + 4) * 256, (r.y + r.h - 2) * 256),
                ((r.x + r.w - 4) * 256, (r.y + r.h - 2) * 256),
                512,
                MINT,
                255,
            );
        }
        if ui.scene_nodes(id, scene).next().is_none() {
            centered_fitted(
                c,
                Rect::new(
                    layout.content.x + 24,
                    layout.content.y + 48,
                    layout.content.w - 48,
                    48,
                ),
                ui.tr("Aucun contenu à afficher"),
                Font::Body,
                SECONDARY,
            );
        }
    } else {
        centered_fitted(
            c,
            Rect::new(
                layout.content.x + 24,
                layout.content.y + 48,
                layout.content.w - 48,
                48,
            ),
            ui.tr("Ouverture…"),
            Font::Body,
            SECONDARY,
        );
    }
    c.set_clip(clip);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn desktop_content(
    c: &mut Canvas<'_>,
    ui: &UiState,
    id: AppId,
    scene: Option<&AppScene>,
    area: layout::application::AppLayout,
    now: u64,
    interactive: bool,
) {
    if interactive
        && let Some(current) = scene
        && let Some((from, to, style)) = ui.native_routes.layers(id, current, now, ui.handedness())
    {
        let (clip, x, alpha) = (c.clip(), c.offset_x, c.opacity);
        for (scene, layer) in [(from, style.from), (to, style.to)] {
            let left = area.content.x + layer.clip.x * area.content.w / crate::WIDTH as i32;
            let right = area.content.x
                + (layer.clip.x + layer.clip.w) * area.content.w / crate::WIDTH as i32;
            c.set_clip(clip.intersection(Rect::new(
                left,
                area.content.y,
                (right - left).max(0),
                area.content.h,
            )));
            c.offset_x = x + layer.x * area.content.w / crate::WIDTH as i32;
            c.opacity = (u16::from(alpha) * u16::from(layer.alpha) / 255) as u8;
            content_scene(
                c,
                ui,
                id,
                Some(scene),
                area,
                now,
                None,
                core::ptr::eq(scene, current),
            );
        }
        c.set_clip(clip);
        c.offset_x = x;
        c.opacity = alpha;
        return;
    }
    content_scene(c, ui, id, scene, area, now, None, interactive);
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use gen_app_contract::{
        AppError, Resource,
        scene::{AppEvent, Visibility},
    };
    use gen_builtin_apps::{Kind, Services};

    struct Local;
    impl Services for Local {
        fn read(&mut self, _: &mut [u8]) -> Result<usize, AppError> {
            Err(AppError::NotFound)
        }
        fn write(&mut self, _: &[u8]) -> Result<(), AppError> {
            Ok(())
        }
        fn resource(&mut self, _: Resource) -> Result<(), AppError> {
            Err(AppError::Unsupported)
        }
    }

    #[test]
    fn complete_native_windows_never_depend_on_previous_frame_pixels() {
        let mut first = vec![0; crate::PIXELS];
        let mut second = vec![0; crate::PIXELS];
        let mut ui = UiState::new();
        assert_ne!(INK, DEEP);
        for kind in [
            Kind::Phone,
            Kind::Contacts,
            Kind::Camera,
            Kind::Messages,
            Kind::Notes,
            Kind::Atlas,
        ] {
            let mut scene = gen_builtin_apps::handle(kind, AppEvent::Start, &mut Local);
            for contrast in [false, true] {
                ui.high_contrast = contrast;
                for header in [Visibility::Visible, Visibility::Hidden] {
                    for titlebar in [Visibility::Visible, Visibility::Hidden] {
                        scene.chrome.system_header = header;
                        scene.chrome.titlebar = titlebar;
                        first.fill(INK);
                        second.fill(DEEP);
                        for pixels in [&mut first, &mut second] {
                            window_scene(
                                &mut Canvas::new(pixels, crate::WIDTH, crate::HEIGHT).unwrap(),
                                &ui,
                                kind.id(),
                                Some(&scene),
                                1000,
                                false,
                            );
                        }
                        assert_eq!(
                            first, second,
                            "native window left pixels of its predecessor"
                        );
                    }
                }
            }
        }
        // Loading and empty scenes have the same full-surface obligation.
        for scene in [None, Some(AppScene::default())] {
            first.fill(INK);
            second.fill(DEEP);
            for pixels in [&mut first, &mut second] {
                window_scene(
                    &mut Canvas::new(pixels, crate::WIDTH, crate::HEIGHT).unwrap(),
                    &ui,
                    AppId::Notes,
                    scene.as_ref(),
                    1000,
                    true,
                );
            }
            assert_eq!(first, second);
        }
    }
}
