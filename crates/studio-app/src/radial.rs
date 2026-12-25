//! Six consistent semantic actions per level; geometry, not custom shaders.
use crate::{
    Hand, Intent, Operation,
    geometry::{Anchor, Rect},
};
use gen_studio::{Axis, Component, Layout};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Level {
    Root,
    Add,
    Containers,
    Edit,
    Project,
    Preview,
    Package,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Item {
    pub label: &'static str,
    pub symbol: gen_uix::Symbol,
    pub intent: Intent,
}
#[derive(Clone, Copy)]
pub struct Menu {
    level: Option<Level>,
    pub anchor: Anchor,
    pub hover: Option<usize>,
    focus: usize,
}
impl Default for Menu {
    fn default() -> Self {
        Self::new()
    }
}
impl Menu {
    pub const fn new() -> Self {
        Self {
            level: None,
            anchor: Anchor::centered(),
            hover: None,
            focus: 0,
        }
    }
    pub fn open(&self) -> bool {
        self.level.is_some()
    }
    pub fn level(&self) -> Option<Level> {
        self.level
    }
    pub fn show(&mut self, level: Level, hand: Hand) {
        if self.level.is_none() && self.anchor == Anchor::centered() {
            self.anchor.x = if hand == Hand::Right { 48000 } else { 17535 };
        }
        self.level = Some(level);
        self.hover = None;
        self.focus = 0;
    }
    pub fn close(&mut self) {
        self.level = None;
        self.hover = None;
        self.focus = 0;
    }
    pub fn back(&mut self) {
        match self.level {
            Some(Level::Containers) => self.show(Level::Add, Hand::Right),
            Some(Level::Root) | None => self.close(),
            _ => self.show(Level::Root, Hand::Right),
        }
    }
    pub fn anchor_at(&mut self, x: i32, y: i32, w: u16, h: u16) {
        self.anchor = Anchor::from_point(x, y, w, h);
    }
    pub fn focus(&mut self, delta: i8) {
        self.focus = (self.focus as i32 + i32::from(delta)).rem_euclid(6) as usize;
        self.hover = Some(self.focus);
    }
    pub fn selected(&self, selection: bool) -> Option<Intent> {
        self.action(self.hover.unwrap_or(self.focus), selection)
    }
    pub fn action(&self, index: usize, selection: bool) -> Option<Intent> {
        self.item(index, selection).map(|item| item.intent)
    }
    pub fn item(&self, index: usize, selection: bool) -> Option<Item> {
        use gen_uix::Symbol as S;
        let (label, symbol, intent) = match (self.level?, index) {
            (Level::Root, 0) => ("Ajouter", S::Plus, Intent::Menu(Level::Add)),
            (Level::Root, 1) => ("Modifier", S::Note, Intent::Menu(Level::Edit)),
            (Level::Root, 2) => ("Données", S::Note, Intent::Panel(crate::Panel::Data)),
            (Level::Root, 3) => ("Logique", S::Arrow, Intent::Panel(crate::Panel::Logic)),
            (Level::Root, 4) => ("Projet", S::Compass, Intent::Menu(Level::Project)),
            (Level::Root, 5) => ("Fermer", S::Erase, Intent::CloseMenu),
            (Level::Add, 0) => ("Texte", S::Note, Intent::Add(Component::Text)),
            (Level::Add, 1) => ("Bouton", S::Check, Intent::Add(Component::Button)),
            (Level::Add, 2) => ("Conteneur", S::Plus, Intent::Menu(Level::Containers)),
            (Level::Add, 3) => ("Saisie", S::Note, Intent::Add(Component::Input)),
            (Level::Add, 4) => ("Interrupteur", S::Check, Intent::Add(Component::Toggle)),
            (Level::Add, 5) => ("Retour", S::Back, Intent::Menu(Level::Root)),
            (Level::Containers, 0) => (
                "Colonne",
                S::Arrow,
                Intent::Add(Component::Container(Layout::Flow {
                    axis: Axis::Column,
                    gap: 12,
                    padding: 12,
                })),
            ),
            (Level::Containers, 1) => (
                "Ligne",
                S::Arrow,
                Intent::Add(Component::Container(Layout::Flow {
                    axis: Axis::Row,
                    gap: 12,
                    padding: 12,
                })),
            ),
            (Level::Containers, 2) => (
                "Canevas libre",
                S::Locate,
                Intent::Add(Component::Container(Layout::Canvas)),
            ),
            (Level::Containers, 5) => ("Retour", S::Back, Intent::Menu(Level::Add)),
            (Level::Edit, 0) if selection => ("Dupliquer", S::Plus, Intent::Duplicate),
            (Level::Edit, 1) => ("Annuler", S::Back, Intent::Undo),
            (Level::Edit, 2) => ("Rétablir", S::Arrow, Intent::Redo),
            (Level::Edit, 3) if selection => (
                "Propriétés",
                S::Note,
                Intent::Panel(crate::Panel::Properties),
            ),
            (Level::Edit, 4) if selection => ("Supprimer", S::Trash, Intent::Delete),
            (Level::Edit, 5) => ("Retour", S::Back, Intent::Menu(Level::Root)),
            (Level::Project, 0) => ("Enregistrer", S::Check, Intent::Operation(Operation::Save)),
            (Level::Project, 1) => ("Compiler", S::Arrow, Intent::Operation(Operation::Build)),
            (Level::Project, 2) => (
                "Vérifier",
                S::Lock,
                Intent::Operation(Operation::ReviewInstall),
            ),
            (Level::Project, 3) => ("Version", S::Note, Intent::Menu(Level::Package)),
            (Level::Project, 4) => ("Aperçu", S::Compass, Intent::Menu(Level::Preview)),
            (Level::Project, 5) => ("Retour", S::Back, Intent::Menu(Level::Root)),
            (Level::Preview, 0) => ("Hors ligne", S::Lock, Intent::Preview),
            (Level::Preview, 1) => ("Lecture / test", S::Compass, Intent::PreviewReadOnly),
            (Level::Preview, 5) => ("Retour", S::Back, Intent::Menu(Level::Project)),
            (Level::Package, 0) => ("Nouvelle version", S::Plus, Intent::NextVersion),
            (Level::Package, 5) => ("Retour", S::Back, Intent::Menu(Level::Project)),
            _ => return None,
        };
        Some(Item {
            label,
            symbol,
            intent,
        })
    }
    pub fn geometry(&self, width: u16, height: u16, hand: Hand) -> Geometry {
        let mut actions = [Rect::default(); 6];
        let compact = height < 340;
        let mut center = self.anchor.point(width, height);
        if compact {
            let w = (width - 24 - 8) / 2;
            let top = (height.saturating_sub(160)) / 2;
            for (i, r) in actions.iter_mut().enumerate() {
                *r = Rect::new(
                    12 + (i % 2) as u16 * (w + 8),
                    top + 24 + (i / 2) as u16 * 44,
                    w,
                    44,
                );
            }
        } else {
            center[0] = center[0].clamp(112, i32::from(width) - 112);
            center[1] = center[1].clamp(132, i32::from(height) - 112);
            let directions = [
                [0, -84],
                [73, -42],
                [73, 42],
                [0, 84],
                [-73, 42],
                [-73, -42],
            ];
            for (i, r) in actions.iter_mut().enumerate() {
                let mut dx = directions[i][0];
                if hand == Hand::Left {
                    dx = -dx;
                }
                *r = Rect::new(
                    (center[0] + dx - 24) as u16,
                    (center[1] + directions[i][1] - 24) as u16,
                    48,
                    48,
                );
            }
        }
        Geometry {
            actions,
            center,
            compact,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    pub actions: [Rect; 6],
    pub center: [i32; 2],
    pub compact: bool,
}
impl Geometry {
    pub fn hit(self, x: i32, y: i32) -> Option<usize> {
        self.actions.iter().position(|rect| rect.contains(x, y))
    }
}
