//! Windowed composition shares the CPU/GPU Canvas and the existing native
//! scene painter. No per-window pixel surface, copy, blur or allocation.
use super::*;

#[derive(Default)]
struct Counter(usize);
impl gen_graphics::Painter for Counter {
    fn push(&mut self, _: gen_graphics::Command) {
        self.0 = self.0.saturating_add(1);
    }
}
impl UiState {
    /// Exact common-painter draw count, plus a conservative fixed allowance for
    /// source preparation commands. Never records a partial executable frame.
    pub fn desktop_gpu_command_count(&self, shell: &Shell, now: u64) -> Option<usize> {
        if !self.desktop_composition() {
            return None;
        }
        let mut counter = Counter::default();
        let mut canvas = Canvas::recording(&mut counter, crate::WIDTH, crate::HEIGHT)?
            .with_graphics_mode(self.graphics_mode())
            .with_material_backdrop(crate::MaterialBackdrop::new(
                crate::Backdrop::Texture(gen_graphics::ImageId::WALLPAPER),
                crate::Backdrop::Texture(gen_graphics::ImageId::FROST),
            ))
            .with_material_options(
                self.desktop.glass_refraction(),
                self.animating(now) || self.interacting(),
            )
            .with_visual(self.desktop.appearance(), self.wallpaper_offset(now));
        draw(
            &mut canvas,
            self,
            shell,
            now,
            crate::Backdrop::Texture(gen_graphics::ImageId::WALLPAPER),
            crate::Backdrop::Texture(gen_graphics::ImageId::FROST),
        );
        super::chrome(
            &mut canvas,
            self,
            shell,
            now,
            crate::Backdrop::Texture(gen_graphics::ImageId::FROST),
        );
        Some(counter.0.saturating_add(128))
    }
    pub fn desktop_gpu_fits(&self, shell: &Shell, now: u64) -> bool {
        self.desktop_gpu_command_count(shell, now)
            .is_none_or(|n| n <= gen_graphics::MAX_COMMANDS)
    }
}

pub(crate) fn draw(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    wallpaper: crate::Backdrop<'_>,
    frost: crate::Backdrop<'_>,
) {
    if ui.terminal_fullscreen() {
        super::terminal::draw(c, ui, now, true);
        return;
    }
    if layout::desktop::ENABLED && ui.modal == Some(Modal::Controls) {
        // The wallpaper pair is already filtered by the retained owner. Mix
        // its endpoints globally with the existing reversible Controls motion;
        // never capture or filter the private windows during a gesture.
        crate::composition::controls_backdrop(
            c,
            crate::MaterialBackdrop::new(wallpaper, frost),
            ui.progress(now),
        );
    } else {
        c.copy(wallpaper);
    }
    if !layout::desktop::ENABLED {
        super::launcher_composition(c, ui, shell, now, frost);
    }
    let original = c.clip();
    if layout::desktop::ENABLED
        && let Some((_, _, bounds)) = ui.desktop_windows.preview
    {
        let r = crate::state::desktop_windows::rect(bounds).inset(4);
        c.round_rect(r, 16, MINT, 24);
        c.line(r.x + 16, r.y, r.x + r.w - 16, r.y, MINT, 150);
    }
    let occluded =
        layout::desktop::ENABLED && ui.modal == Some(Modal::Controls) && ui.progress(now) == 1024;
    for window in ui
        .desktop_windows
        .owner
        .windows()
        .filter(|window| !window.minimized && !occluded)
    {
        let opacity = ui.desktop_window_opacity(window.app, now);
        if opacity == 0 {
            continue;
        }
        let b = crate::state::desktop_windows::rect(
            ui.desktop_bounds_at(window.app, now)
                .unwrap_or(window.bounds),
        );
        let alpha = c.opacity;
        c.opacity = (u16::from(alpha) * u16::from(opacity) / 255) as u8;
        if layout::desktop::ENABLED {
            c.set_clip(original);
            c.shadow(
                b,
                12,
                8,
                if ui.modal == Some(Modal::Application(window.app)) {
                    42
                } else {
                    24
                },
            );
        }
        c.set_clip(original.intersection(b));
        Material::Window.paint(c, b, 16, None, ui.high_contrast);
        let active = ui.modal == Some(Modal::Application(window.app));
        let controls = ui.desktop_window_controls(window);
        let title = ui.desktop_window_title_target(window);
        if layout::desktop::ENABLED {
            application_icon(
                c,
                ui,
                Rect::new(title.x, title.y + (title.h - 24) / 2, 24, 24),
                window.app,
                false,
                None,
            );
        }
        fitted(
            c,
            title.x + if layout::desktop::ENABLED { 34 } else { 0 },
            b.y + if layout::desktop::ENABLED { 12 } else { 16 },
            (title.w - if layout::desktop::ENABLED { 34 } else { 0 }).max(0),
            ui.app_label(window.app),
            Font::Label,
            if active { INK } else { SECONDARY },
        );
        if layout::desktop::ENABLED {
            for (index, r) in controls.into_iter().enumerate() {
                super::desktop_shell::window_button(c, ui, window, index, r);
            }
        } else {
            round_button(c, controls[0], Icon::Down, SECONDARY, false);
            round_button(c, controls[1], Icon::Grid, SECONDARY, false);
            round_button(
                c,
                controls[2],
                Icon::Close,
                if active { RED } else { SECONDARY },
                false,
            );
        }
        let scene = if active {
            ui.app_scene.as_ref()
        } else {
            ui.workspace.preview(window.app)
        };
        if layout::desktop::ENABLED && window.app == gen_app_contract::AppId::Settings {
            super::desktop_shell::settings(c, ui, shell, now);
        } else if window.app == AppId::Terminal {
            super::terminal::draw(c, ui, now, active);
        } else if let Some(area) = ui.desktop_layout(window.app) {
            if let Some(back) = area.close(ui.handedness()) {
                back_button(c, back, false);
            }
            super::application::desktop_content(c, ui, window.app, scene, area, now, active);
        }
        c.line(
            b.x + b.w - 15,
            b.y + b.h - 5,
            b.x + b.w - 5,
            b.y + b.h - 15,
            SECONDARY,
            180,
        );
        c.line(
            b.x + b.w - 10,
            b.y + b.h - 5,
            b.x + b.w - 5,
            b.y + b.h - 10,
            SECONDARY,
            180,
        );
        if let Some((id, edges)) = ui
            .desktop_windows
            .hover
            .filter(|(id, _)| *id == window.id())
        {
            use gen_desktop::windows::ResizeEdges as E;
            let _ = id;
            if edges.has(E::LEFT) {
                c.line(b.x + 1, b.y + 16, b.x + 1, b.y + b.h - 16, MINT, 230);
            }
            if edges.has(E::RIGHT) {
                c.line(
                    b.x + b.w - 2,
                    b.y + 16,
                    b.x + b.w - 2,
                    b.y + b.h - 16,
                    MINT,
                    230,
                );
            }
            if edges.has(E::TOP) {
                c.line(b.x + 16, b.y + 1, b.x + b.w - 16, b.y + 1, MINT, 230);
            }
            if edges.has(E::BOTTOM) {
                c.line(
                    b.x + 16,
                    b.y + b.h - 2,
                    b.x + b.w - 16,
                    b.y + b.h - 2,
                    MINT,
                    230,
                );
            }
        }
        c.opacity = alpha;
    }
    c.set_clip(original);
    if layout::desktop::ENABLED {
        super::desktop_shell::overlay(c, ui, shell, now, frost);
    }
    if ui.home_search_visible() && !layout::desktop::ENABLED {
        super::search::inline(c, ui, shell, now, frost);
    }
    super::keyboard::on_surface(c, ui, now, None);
}
