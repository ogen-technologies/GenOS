//! Borrowed, allocation-free native projection. The compositor owns materials.
use super::*;
use gen_app_contract::scene::segmented::Begin;
use gen_uix::{Bounds as B, Surface, Symbol, TextStyle as T, Tone, View};
impl Editor {
    /// Legacy 32-node projection. Oversized preview is rejected, never truncated.
    pub fn compose(&self, scene: &mut AppScene) -> Result<()> {
        if self.active && self.mode == Mode::Preview {
            let preview = self.preview.as_ref().ok_or(Error::Invalid)?;
            if preview.projection_segments()? != 1 {
                return Err(Error::Capacity);
            }
            preview.compose_segment(scene, self.viewport, 0)?;
            scene.chrome.can_go_back = true;
            self.preview_title(scene);
            return Ok(());
        }
        let mut view = View::responsive(scene, self.editor_title(), self.viewport);
        self.draw(&mut view)?;
        view.finish().map_err(|_| Error::Capacity)
    }
    /// Compose the first chunk and derive segment count from the same tree.
    pub fn publication(&self, scene: &mut AppScene) -> Result<Begin> {
        let count = if self.active && self.mode == Mode::Preview {
            let preview = self.preview.as_ref().ok_or(Error::Invalid)?;
            preview.compose_segment(scene, self.viewport, 0)?;
            scene.chrome.can_go_back = true;
            self.preview_title(scene);
            preview.projection_segments()?
        } else {
            let mut view = gen_uix::segmented::view(scene, self.editor_title(), self.viewport, 0)
                .map_err(|_| Error::Invalid)?;
            self.draw(&mut view)?;
            let count = view.node_count().div_ceil(32).max(1);
            view.finish().map_err(|_| Error::Capacity)?;
            count
        };
        if count > 4 {
            return Err(Error::Capacity);
        }
        Ok(Begin {
            generation: self.generation,
            segments: count as u8,
        })
    }
    pub fn compose_segment(&self, index: u8, scene: &mut AppScene) -> Result<()> {
        if self.active && self.mode == Mode::Preview {
            self.preview
                .as_ref()
                .ok_or(Error::Invalid)?
                .compose_segment(scene, self.viewport, usize::from(index))?;
            scene.chrome.can_go_back = true;
            self.preview_title(scene);
            return Ok(());
        }
        let mut view = gen_uix::segmented::view(scene, self.editor_title(), self.viewport, index)
            .map_err(|_| Error::Invalid)?;
        self.draw(&mut view)?;
        view.finish().map_err(|_| Error::Capacity)
    }
    fn draw(&self, view: &mut View<'_>) -> Result<()> {
        view.back_navigation(true);
        if !self.active {
            view.text(
                B::new(16, 16, self.viewport.width - 32, 44),
                "Studio suspendu",
                T::Body,
            );
            return Ok(());
        }
        if self.reviewing {
            return self.draw_review(view);
        }
        let tools = [
            (Symbol::Note, "Édition"),
            (Symbol::Back, "Annuler"),
            (Symbol::Arrow, "Rétablir"),
            (Symbol::Compass, "Aperçu"),
            (Symbol::Send, "Projet"),
            (Symbol::Plus, "Outils"),
        ];
        for (index, (symbol, label)) in tools.into_iter().enumerate() {
            let enabled = match index {
                1 => self.mode == Mode::Edit && self.workspace.can_undo(),
                2 => self.mode == Mode::Edit && self.workspace.can_redo(),
                _ => true,
            };
            if enabled {
                view.action(
                    index as u16 + 1,
                    self.layout.tool(index as u16).bounds(),
                    symbol,
                    if index == 0 && self.mode == Mode::Edit {
                        Tone::Accent
                    } else {
                        Tone::Quiet
                    },
                    label,
                );
            } else {
                view.symbol(self.layout.tool(index as u16).bounds(), symbol, Tone::Quiet);
            }
        }
        if self.layout.tabs.is_some() && !self.menu.open() {
            for (index, label) in ["Canevas", "Arbre", "Détails", "Données", "Logique"]
                .into_iter()
                .enumerate()
            {
                let panel = [
                    Panel::Canvas,
                    Panel::Tree,
                    Panel::Properties,
                    Panel::Data,
                    Panel::Logic,
                ][index];
                let r = self.layout.tab(index as u16);
                view.action(
                    20 + index as u16,
                    B::new(r.x + (r.w - 44) / 2, r.y, 44, 44),
                    [
                        Symbol::Compass,
                        Symbol::Note,
                        Symbol::Locate,
                        Symbol::Note,
                        Symbol::Arrow,
                    ][index],
                    if self.panel == panel {
                        Tone::Accent
                    } else {
                        Tone::Quiet
                    },
                    label,
                );
                view.text(B::new(r.x, r.y + 44, r.w, 20), label, T::CaptionCenter);
            }
        }
        // Legacy overlays retain the canvas context within their 32-node cap.
        if self.menu.open() && !self.segmented {
            self.draw_canvas(view, 2)?;
        } else if self.panel == Panel::Data {
            self.draw_data(view)?;
        } else if self.panel == Panel::Logic {
            self.draw_logic(view)?;
        } else {
            if self.layout.desktop || self.panel == Panel::Canvas {
                self.draw_canvas(view, self.canvas_limit())?;
            }
            if self.layout.desktop || self.panel == Panel::Tree {
                self.draw_tree(view)?;
            }
            if self.layout.desktop || self.panel == Panel::Properties {
                self.draw_properties(view);
            }
            if self.tree.len() > self.visible_nodes()
                && (self.layout.desktop || self.panel == Panel::Tree)
            {
                view.action(
                    30,
                    self.layout.previous.bounds(),
                    Symbol::Back,
                    Tone::Quiet,
                    "Éléments précédents",
                );
                view.action(
                    31,
                    self.layout.next.bounds(),
                    Symbol::Arrow,
                    Tone::Quiet,
                    "Éléments suivants",
                );
            }
        }
        view.text(
            self.layout.status.bounds(),
            if let Some(error) = if self.panel == Panel::Data {
                self.data.error
            } else if self.panel == Panel::Logic {
                self.logic.error
            } else {
                None
            } {
                edit_error(error)
            } else {
                status(self.status, self.mode)
            },
            T::Status,
        );
        if self.menu.open() {
            self.draw_menu(view)?;
        }
        Ok(())
    }
    fn editor_title(&self) -> &str {
        if self.active {
            self.workspace.project().name.as_str()
        } else {
            "Studio"
        }
    }
    fn draw_tree(&self, view: &mut View<'_>) -> Result<()> {
        let r = self.layout.tree;
        view.surface(r.bounds(), Surface::Inset);
        for (index, entry) in self
            .tree
            .iter()
            .skip(self.node_offset)
            .take(self.visible_nodes())
            .enumerate()
        {
            let node = self
                .workspace
                .project()
                .nodes
                .get(usize::from(entry.index))
                .ok_or(Error::Invalid)?;
            let indent = u16::from(entry.depth.min(4)) * 8;
            let rect = Rect::new(r.x + indent, r.y + index as u16 * 44, r.w - indent, 44);
            if self.selected == Some(node.id) {
                view.surface(rect.bounds(), Surface::Accent);
            }
            view.row(
                SELECT_BASE + index as u16,
                rect.bounds(),
                if matches!(node.component, Component::Container(_)) {
                    Symbol::Compass
                } else {
                    Symbol::Note
                },
                if node.label.is_empty() {
                    editing::component_name(node.component)
                } else {
                    node.label.as_str()
                },
            );
        }
        Ok(())
    }
    fn draw_canvas(&self, view: &mut View<'_>, limit: usize) -> Result<()> {
        let area = self.layout.canvas;
        view.canvas_continuous(CANVAS_NODE, area.bounds(), Surface::Inset);
        if self.workspace.project().nodes.len() == 1 {
            view.text(
                B::new(area.x + 12, area.y + 12, area.w - 24, 64),
                "Votre page commence ici. Activez Édition puis Ajouter pour créer un élément.",
                T::Muted,
            );
            return Ok(());
        }
        for (index, placed) in self.plan.nodes().iter().take(limit).enumerate() {
            let node = self
                .workspace
                .project()
                .nodes
                .iter()
                .find(|n| n.id == placed.id)
                .ok_or(Error::Missing(placed.id))?;
            let mut rect = Rect::from(placed.bounds).translate(area.x, area.y)?;
            if let Some(capture) = self.capture.filter(|c| c.node == placed.id && c.moved) {
                let x = (i32::from(capture.bounds.x) + capture.current[0] - capture.start[0])
                    .clamp(0, i32::from(area.w.saturating_sub(rect.w)));
                let y = (i32::from(capture.bounds.y) + capture.current[1] - capture.start[1])
                    .clamp(0, i32::from(area.h.saturating_sub(rect.h)));
                rect.x = area.x + x as u16;
                rect.y = area.y + y as u16;
            }
            let selected = self.selected == Some(placed.id);
            if matches!(node.component, Component::Container(_)) {
                if node.parent.is_some() || selected {
                    view.surface_id(
                        8000 + index as u16 * 2,
                        rect.bounds(),
                        if selected {
                            Surface::Accent
                        } else {
                            Surface::Glass
                        },
                    );
                }
                continue;
            }
            if selected || !matches!(node.component, Component::Text) {
                view.surface_id(
                    8000 + index as u16 * 2,
                    rect.bounds(),
                    if selected {
                        Surface::Accent
                    } else {
                        Surface::Glass
                    },
                );
            }
            let text = node
                .properties
                .iter()
                .find_map(|(p, b)| {
                    if *p == Property::Content {
                        if let Binding::Constant(Value::Text(text)) = b {
                            Some(text.as_str())
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                })
                .unwrap_or_else(|| {
                    if node.label.is_empty() {
                        editing::component_name(node.component)
                    } else {
                        node.label.as_str()
                    }
                });
            let mut end = text.len().min(96);
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            view.text_id(
                8001 + index as u16 * 2,
                rect.bounds(),
                &text[..end],
                if matches!(node.component, Component::Button) {
                    T::BodyCenter
                } else {
                    T::Body
                },
            );
        }
        Ok(())
    }
    fn draw_properties(&self, view: &mut View<'_>) {
        let r = self.layout.properties;
        view.surface(r.bounds(), Surface::Inset);
        if self.selected.is_none() {
            view.text(
                B::new(r.x + 12, r.y + 12, r.w - 24, 64),
                "Sélectionnez un élément dans le canevas ou dans l’arbre.",
                T::Muted,
            );
            return;
        }
        let half = (r.w - 12) / 2;
        view.button(35, B::new(r.x, r.y, half, 44), "Nom");
        view.button(36, B::new(r.x + half + 12, r.y, half, 44), "Contenu");
        let field = Rect::new(r.x, r.y + 52, r.w, 44);
        let (id, text) = if self.field == Field::Label {
            (LABEL_FIELD, self.label.as_str())
        } else {
            (CONTENT_FIELD, self.content.as_str())
        };
        if self.mode == Mode::Edit {
            view.input(id, field.bounds(), text);
            if self.field_dirty {
                view.button(
                    34,
                    B::new(
                        r.x,
                        if r.h >= 148 {
                            r.y + 104
                        } else {
                            self.layout.previous.y
                        },
                        r.w,
                        44,
                    ),
                    "Appliquer",
                );
            }
        } else {
            view.text(field.bounds(), text, T::Body);
        }
    }
    fn draw_menu(&self, view: &mut View<'_>) -> Result<()> {
        let g = self
            .menu
            .geometry(self.viewport.width, self.viewport.height, self.hand);
        view.canvas_continuous(
            RADIAL_NODE,
            B::new(0, 0, self.viewport.width, self.viewport.height),
            Surface::Glass,
        );
        let title = match self.menu.level() {
            Some(radial::Level::Root) => "Outils",
            Some(radial::Level::Add) => "Ajouter",
            Some(radial::Level::Containers) => "Conteneurs",
            Some(radial::Level::Edit) => "Modifier",
            Some(radial::Level::Project) => "Projet",
            Some(radial::Level::Preview) => "Aperçu",
            Some(radial::Level::Package) => "Version",
            None => return Ok(()),
        };
        let title_rect = if g.compact {
            B::new(12, 0, self.viewport.width - 72, 24)
        } else {
            B::new((g.center[0] - 46) as u16, (g.center[1] - 18) as u16, 92, 36)
        };
        view.text(title_rect, title, T::CaptionCenter);
        for (index, r) in g.actions.iter().enumerate() {
            if let Some(item) = self.menu.item(index, self.selected.is_some()) {
                let enabled = self.allowed_menu(item.intent);
                if self.menu.hover == Some(index) {
                    view.surface(r.bounds(), Surface::Accent);
                }
                if enabled {
                    if g.compact {
                        view.row(900 + index as u16, r.bounds(), item.symbol, item.label);
                    } else {
                        view.action(
                            900 + index as u16,
                            r.bounds(),
                            item.symbol,
                            if matches!(item.intent, Intent::Delete) {
                                Tone::Danger
                            } else {
                                Tone::Accent
                            },
                            item.label,
                        );
                    }
                } else {
                    view.symbol(r.bounds(), item.symbol, Tone::Quiet);
                }
                if !g.compact {
                    let y = r.y.saturating_add(r.h);
                    if y + 18 <= self.viewport.height {
                        view.text(
                            B::new(
                                r.x.saturating_sub(22),
                                y,
                                92.min(self.viewport.width - r.x.saturating_sub(22)),
                                18,
                            ),
                            item.label,
                            T::CaptionCenter,
                        );
                    }
                }
            }
        }
        view.action(
            40,
            B::new(self.viewport.width - 56, 4, 44, 44),
            Symbol::Erase,
            Tone::Quiet,
            "Fermer les outils",
        );
        Ok(())
    }
    fn allowed_menu(&self, intent: Intent) -> bool {
        match intent {
            Intent::Add(_)
            | Intent::Delete
            | Intent::Duplicate
            | Intent::ApplyProperties
            | Intent::NextVersion => self.mode == Mode::Edit,
            Intent::Undo => self.mode == Mode::Edit && self.workspace.can_undo(),
            Intent::Redo => self.mode == Mode::Edit && self.workspace.can_redo(),
            Intent::Operation(Operation::ReviewInstall) => {
                self.pending.is_none()
                    && self.artifact.is_some_and(|artifact| {
                        artifact.revision == self.workspace.project().revision
                    })
            }
            Intent::Operation(Operation::Install) => {
                self.pending.is_none()
                    && self.artifact.is_some_and(|artifact| {
                        artifact.revision == self.workspace.project().revision
                    })
                    && self.review.is_some()
                    && self.reviewing
                    && self.review_info.is_some()
            }
            Intent::Operation(_) => self.pending.is_none(),
            _ => true,
        }
    }
    fn preview_title(&self, scene: &mut AppScene) {
        scene.title = Text::literal(match self.preview_access {
            PreviewAccess::Offline => "Aperçu hors ligne · valeurs initiales",
            PreviewAccess::Requested => "Aperçu · accès en attente",
            PreviewAccess::ReadOnly => "Aperçu · lecture et test autorisés",
        });
    }
}
fn edit_error(error: Error) -> &'static str {
    match error {
        Error::Missing(_) => "Ajoutez d’abord la source, la connexion ou la mémoire nécessaire.",
        Error::Type => "Cette valeur ne correspond pas au type choisi.",
        Error::Stale => "Le projet a changé. Rouvrez cette configuration avant de l’appliquer.",
        Error::Capacity => "La capacité de ce document est atteinte. La source reste inchangée.",
        Error::Denied => "Cette action nécessite Édition ou une autorisation explicite.",
        Error::Unsupported => "Ce réglage n’est pas pris en charge par cet outil.",
        _ => "Configuration non valide. Vérifiez les champs avant d’appliquer.",
    }
}
fn status(status: Status, mode: Mode) -> &'static str {
    match status {
        Status::Pending(Operation::Save) => "Enregistrement en cours…",
        Status::Pending(Operation::Build) => "Compilation en cours…",
        Status::Pending(Operation::ReviewInstall) => "Vérification de l’installation…",
        Status::Pending(Operation::Install) => "Installation en cours…",
        Status::Built => "Version compilée · vérification requise",
        Status::ReviewReady => "Version vérifiée · installation à confirmer",
        Status::Installed => "Installation confirmée par le système",
        Status::Failed(Failure::Unavailable) => "Service indisponible sur ce périphérique",
        Status::Failed(Failure::Indeterminate) => {
            "Résultat incertain · vérifier avant de réessayer"
        }
        Status::Failed(_) => "Opération refusée · votre projet est conservé",
        Status::Modified => "Projet modifié · enregistrer la révision",
        Status::Ready if mode == Mode::Edit => "Édition · les gestes se valident au relâchement",
        Status::Ready => "Sélectionnez un élément ou activez Édition",
    }
}
