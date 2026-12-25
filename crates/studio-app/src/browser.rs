//! Private, bounded project browser. The host owns storage and autosave.
use crate::{Failure, Hand, geometry::Layout};
use alloc::{vec, vec::Vec};
use gen_app_contract::{
    Text,
    scene::{AppEvent, AppScene, ViewportMetrics, segmented::Begin},
};
use gen_studio::{Error, Result};
use gen_uix::{Bounds as B, Symbol, TextStyle as T, Tone, View};
pub const PROJECT_LIMIT: usize = 32;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectItem {
    pub id: [u8; 32],
    pub revision: u64,
    pub version: u64,
    pub name: Text<48>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect {
    Create { name: Text<48> },
    Open { id: [u8; 32], revision: u64 },
    Delete { id: [u8; 32], revision: u64 },
    Close,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Page {
    Projects,
    Create,
    Delete(ProjectItem),
}
pub struct Browser {
    items: Vec<ProjectItem>,
    viewport: ViewportMetrics,
    hand: Hand,
    reduced_motion: bool,
    page: Page,
    offset: usize,
    name: Text<48>,
    pending: bool,
    failure: Option<Failure>,
    generation: u64,
    active: bool,
}
impl Browser {
    pub fn new() -> Result<Self> {
        let mut items = Vec::new();
        items
            .try_reserve_exact(PROJECT_LIMIT)
            .map_err(|_| Error::Capacity)?;
        Ok(Self {
            items,
            viewport: ViewportMetrics {
                revision: 1,
                ..ViewportMetrics::legacy()
            },
            hand: Hand::Right,
            reduced_motion: false,
            page: Page::Projects,
            offset: 0,
            name: Text::EMPTY,
            pending: false,
            failure: None,
            generation: 1,
            active: true,
        })
    }
    pub fn configure(
        &mut self,
        viewport: ViewportMetrics,
        hand: Hand,
        reduced_motion: bool,
    ) -> Result<()> {
        viewport.validate().map_err(|_| Error::Invalid)?;
        Layout::new(viewport.width, viewport.height)?;
        self.viewport = viewport;
        self.hand = hand;
        self.reduced_motion = reduced_motion;
        self.clamp();
        self.changed()
    }
    pub fn update(&mut self, items: &[ProjectItem]) -> Result<()> {
        if !self.active {
            return Err(Error::Denied);
        }
        if items.len() > PROJECT_LIMIT {
            return Err(Error::Capacity);
        }
        for (i, item) in items.iter().enumerate() {
            if item.id == [0; 32]
                || item.revision == 0
                || item.version == 0
                || item.name.is_empty()
                || items[..i].iter().any(|other| other.id == item.id)
            {
                return Err(Error::Invalid);
            }
        }
        if let Page::Delete(item) = self.page
            && !items.contains(&item)
        {
            self.page = Page::Projects;
        }
        self.erase_items();
        self.items.extend_from_slice(items);
        self.pending = false;
        self.failure = None;
        self.clamp();
        self.changed()
    }
    pub fn failure(&mut self, failure: Failure) -> Result<()> {
        self.pending = false;
        self.failure = Some(failure);
        self.changed()
    }
    /// The host completed opening a project or explicitly returned from its
    /// editor. A metadata refresh alone does not retire an unfinished form.
    pub fn show_projects(&mut self) -> Result<()> {
        if !self.active {
            return Err(Error::Denied);
        }
        self.retire_page();
        self.name.clear();
        self.pending = false;
        self.failure = None;
        self.clamp();
        self.changed()
    }
    pub fn handle(&mut self, event: AppEvent) -> Result<Vec<Effect>> {
        let result = self.handle_ui(event);
        if self.active
            && let Err(error) = result
        {
            if error != Error::Busy {
                self.failure = Some(Failure::Invalid);
                self.changed()?;
            }
            return Ok(Vec::new());
        }
        result
    }
    fn handle_ui(&mut self, event: AppEvent) -> Result<Vec<Effect>> {
        if matches!(event, AppEvent::Stop | AppEvent::Suspend) {
            self.active = false;
            self.erase_items();
            self.name.clear();
            self.retire_page();
            self.pending = false;
            self.changed()?;
            return Ok(Vec::new());
        }
        if !self.active {
            return Err(Error::Denied);
        }
        if self.pending {
            return Err(Error::Busy);
        }
        let effect = match event {
            AppEvent::ViewportChanged(viewport) => {
                self.configure(viewport, self.hand, self.reduced_motion)?;
                None
            }
            AppEvent::Back => {
                if self.page == Page::Projects {
                    Some(Effect::Close)
                } else {
                    self.page = Page::Projects;
                    self.name.clear();
                    None
                }
            }
            AppEvent::TextChanged(800, text) if self.page == Page::Create => {
                self.name = Text::new(text.as_str()).map_err(|_| Error::Capacity)?;
                None
            }
            AppEvent::Activate(1) => {
                self.page = Page::Create;
                self.name.clear();
                None
            }
            AppEvent::Activate(2) if self.page == Page::Create => {
                let name = Text::new(self.name.as_str().trim()).map_err(|_| Error::Invalid)?;
                if name.is_empty() {
                    return Err(Error::Invalid);
                }
                Some(Effect::Create { name })
            }
            AppEvent::Activate(3) => {
                self.page = Page::Projects;
                self.name.clear();
                None
            }
            AppEvent::Activate(4) if matches!(self.page, Page::Delete(_)) => {
                let Page::Delete(item) = self.page else {
                    return Err(Error::Invalid);
                };
                if !self.items.contains(&item) {
                    return Err(Error::Stale);
                }
                Some(Effect::Delete {
                    id: item.id,
                    revision: item.revision,
                })
            }
            AppEvent::Activate(30) => {
                self.offset = self.offset.saturating_sub(self.rows());
                None
            }
            AppEvent::Activate(31) => {
                self.offset += self.rows();
                self.clamp();
                None
            }
            AppEvent::Activate(id @ 100..=107) if self.page == Page::Projects => {
                let item = self
                    .items
                    .get(self.offset + usize::from(id - 100))
                    .ok_or(Error::Invalid)?;
                Some(Effect::Open {
                    id: item.id,
                    revision: item.revision,
                })
            }
            AppEvent::Activate(id @ 200..=207) if self.page == Page::Projects => {
                let item = *self
                    .items
                    .get(self.offset + usize::from(id - 200))
                    .ok_or(Error::Invalid)?;
                self.page = Page::Delete(item);
                None
            }
            _ => return Ok(Vec::new()),
        };
        self.failure = None;
        self.pending = effect.is_some();
        self.changed()?;
        Ok(effect.map_or_else(Vec::new, |effect| vec![effect]))
    }
    fn rows(&self) -> usize {
        usize::from((self.viewport.height - 156) / 60).clamp(1, 8)
    }
    fn clamp(&mut self) {
        let rows = self.rows();
        self.offset = self
            .offset
            .min(self.items.len().saturating_sub(1) / rows * rows);
    }
    fn erase_items(&mut self) {
        for item in &mut self.items {
            item.name.clear();
            item.id.fill(0);
            item.revision = 0;
            item.version = 0;
        }
        self.items.clear();
    }
    fn retire_page(&mut self) {
        if let Page::Delete(item) = &mut self.page {
            item.name.clear();
            item.id.fill(0);
            item.revision = 0;
            item.version = 0;
        }
        self.page = Page::Projects;
    }
    fn changed(&mut self) -> Result<()> {
        self.generation = self
            .generation
            .checked_add(1)
            .filter(|generation| *generation <= gen_app_contract::scene::segmented::GENERATION_MAX)
            .ok_or(Error::Capacity)?;
        Ok(())
    }
    pub fn compose(&self, scene: &mut AppScene) -> Result<()> {
        let mut view = View::responsive(scene, "Studio", self.viewport);
        self.draw(&mut view);
        view.finish().map_err(|_| Error::Capacity)
    }
    pub fn publication(&self, scene: &mut AppScene) -> Result<Begin> {
        self.compose_segment(0, scene)?;
        Ok(Begin {
            generation: self.generation,
            segments: 1,
        })
    }
    pub fn compose_segment(&self, index: u8, scene: &mut AppScene) -> Result<()> {
        if index != 0 {
            return Err(Error::Invalid);
        }
        self.compose(scene)
    }
    fn draw(&self, view: &mut View<'_>) {
        view.back_navigation(true);
        let width = self.viewport.width - 24;
        if !self.active {
            view.text(B::new(12, 12, width, 44), "Studio suspendu", T::Body);
            return;
        }
        view.text(
            B::new(12, 8, width, 36),
            match self.page {
                Page::Projects => "Vos projets",
                Page::Create => "Nouveau projet",
                Page::Delete(_) => "Supprimer le projet",
            },
            T::Section,
        );
        match self.page {
            Page::Projects => {
                if self.items.is_empty() {
                    view.text(B::new(12,60,width,88),"Créez votre première application. Son code et ses données restent dans votre coffre.",T::Body);
                }
                for (index, item) in self
                    .items
                    .iter()
                    .skip(self.offset)
                    .take(self.rows())
                    .enumerate()
                {
                    let y = 56 + index as u16 * 60;
                    view.row(
                        100 + index as u16,
                        B::new(12, y, width - 52, 52),
                        Symbol::Note,
                        item.name.as_str(),
                    );
                    view.action(
                        200 + index as u16,
                        B::new(self.viewport.width - 56, y + 4, 44, 44),
                        Symbol::Trash,
                        Tone::Quiet,
                        "Supprimer ce projet",
                    );
                }
                if !self.pending {
                    view.button(
                        1,
                        B::new(12, self.viewport.height - 92, width, 44),
                        "Créer une application",
                    );
                }
                if self.offset > 0 {
                    view.action(
                        30,
                        B::new(12, self.viewport.height - 44, 44, 44),
                        Symbol::Back,
                        Tone::Quiet,
                        "Projets précédents",
                    );
                }
                if self.offset + self.rows() < self.items.len() {
                    view.action(
                        31,
                        B::new(self.viewport.width - 56, self.viewport.height - 44, 44, 44),
                        Symbol::Arrow,
                        Tone::Quiet,
                        "Projets suivants",
                    );
                }
            }
            Page::Create => {
                view.text(B::new(12, 56, width, 32), "Nom de l’application", T::Muted);
                view.input(800, B::new(12, 92, width, 44), self.name.as_str());
                if !self.pending && !self.name.as_str().trim().is_empty() {
                    view.button(
                        2,
                        B::new(12, self.viewport.height - 92, width, 44),
                        "Créer le projet",
                    );
                }
            }
            Page::Delete(item) => {
                view.text(B::new(12, 56, width, 44), item.name.as_str(), T::Body);
                view.text(B::new(12,108,width,88),"Document et historique seront supprimés. L’application installée sera conservée.",T::Muted);
                if !self.pending {
                    view.button(
                        4,
                        B::new(12, self.viewport.height - 92, width, 44),
                        "Confirmer la suppression",
                    );
                }
            }
        }
        if self.pending || self.failure.is_some() {
            view.text(
                B::new(64, self.viewport.height - 44, width.saturating_sub(104), 40),
                if self.pending {
                    "Opération en cours…"
                } else {
                    "Opération non confirmée · réessayez"
                },
                T::Status,
            );
        }
    }
}
impl Drop for Browser {
    fn drop(&mut self) {
        self.erase_items();
        self.name.clear();
        self.retire_page();
    }
}
