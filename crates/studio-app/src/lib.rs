//! Native Studio interaction owner. Documents are edited outside drawing;
//! persistence, build, permission review and installation stay in the host.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
pub mod browser;
pub mod data;
mod editing;
pub mod geometry;
mod labels;
pub mod logic;
pub mod radial;
mod render;
mod review;
use alloc::{vec, vec::Vec};
use gen_app_contract::{
    Text,
    scene::{
        AppEvent, AppScene, ViewportMetrics,
        segmented::{PointerPhase, PointerSample},
    },
};
use gen_project_runtime::{Session, layout::Plan};
use gen_studio::{compile::Program, *};
use geometry::{Layout as EditorLayout, Rect};

pub const MAX_EFFECTS: usize = 4;
pub const CANVAS_NODE: u16 = 50;
pub const RADIAL_NODE: u16 = 51;
pub const SELECT_BASE: u16 = 100;
pub const LABEL_FIELD: u16 = 700;
pub const CONTENT_FIELD: u16 = 701;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hand {
    Left,
    Right,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Panel {
    Canvas,
    Tree,
    Properties,
    Data,
    Logic,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Field {
    Label,
    Content,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Inspect,
    Edit,
    Preview,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Save,
    Build,
    ReviewInstall,
    Install,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    pub generation: u64,
    pub epoch: u64,
    pub project: [u8; 32],
    pub revision: u64,
    pub operation: Operation,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Artifact {
    pub digest: [u8; 32],
    pub revision: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Saved,
    Built(Artifact),
    Reviewed {
        artifact: Artifact,
        review: [u8; 32],
    },
    Installed {
        artifact: Artifact,
        application: gen_app_contract::AppId,
        version: u64,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Unavailable,
    Denied,
    Busy,
    Stale,
    Indeterminate,
    Storage,
    Invalid,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Effect {
    Operation {
        ticket: Ticket,
        artifact: Option<Artifact>,
        review: Option<[u8; 32]>,
    },
    Cancel(Ticket),
    /// Retire the host's exact, opaque package review lease.
    CancelReview([u8; 32]),
    Changed {
        project: [u8; 32],
        revision: u64,
    },
    PreviewEvent(AppEvent),
    StopPreview,
    /// An explicit read/test request. Admission belongs to the host policy.
    PreviewOnline(bool),
    ProjectBrowser,
    /// The OS owns the protected prompt and the credential bytes, never Studio.
    ConfigureCredential {
        connection: Id,
        slot: u16,
        kind: CredentialKind,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CredentialKind {
    Bearer,
    Basic,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReviewInfo {
    pub artifact: Artifact,
    pub application: gen_app_contract::AppId,
    pub label: Text<48>,
    pub bundle: Text<64>,
    pub version: u64,
    pub publisher: [u8; 32],
    pub permissions: gen_app_contract::Permissions,
    pub trusted_publisher: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreviewAccess {
    Offline,
    Requested,
    ReadOnly,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Ready,
    Modified,
    Pending(Operation),
    Built,
    ReviewReady,
    Installed,
    Failed(Failure),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Intent {
    Select(Id),
    Panel(Panel),
    Field(Field),
    ToggleEdit,
    Add(Component),
    Delete,
    Duplicate,
    MoveBefore { node: Id, before: Option<Id> },
    Undo,
    Redo,
    ApplyProperties,
    NextVersion,
    Preview,
    PreviewReadOnly,
    LeavePreview,
    TogglePreviewOnline,
    Operation(Operation),
    Menu(radial::Level),
    CloseMenu,
    MenuNext(i8),
    MenuChoose,
    PageNodes(i8),
    PageProject(i8),
    Data(data::Intent),
    Logic(logic::Intent),
}

#[derive(Clone, Copy)]
pub(crate) struct Capture {
    pointer: u8,
    node: Id,
    parent: Id,
    revision: u64,
    page: Id,
    generation: u64,
    viewport: u32,
    start: [i32; 2],
    current: [i32; 2],
    bounds: Rect,
    parent_bounds: Rect,
    placement: Placement,
    started: u64,
    moved: bool,
}
#[derive(Clone, Copy)]
pub(crate) struct Entry {
    id: Id,
    index: u16,
    depth: u8,
}
#[derive(Clone, Copy)]
struct MenuCapture {
    pointer: u8,
    generation: u64,
    viewport: u32,
    started: u64,
    index: Option<usize>,
    anchor: geometry::Anchor,
    drag_anchor: bool,
}
pub struct Editor {
    workspace: Workspace,
    page: Id,
    selected: Option<Id>,
    panel: Panel,
    mode: Mode,
    viewport: ViewportMetrics,
    hand: Hand,
    reduced_motion: bool,
    layout: EditorLayout,
    plan: Plan,
    tree: Vec<Entry>,
    pub(crate) menu: radial::Menu,
    capture: Option<Capture>,
    menu_capture: Option<MenuCapture>,
    node_offset: usize,
    label: Text<96>,
    content: Text<96>,
    field: Field,
    field_dirty: bool,
    generation: u64,
    epoch: u64,
    operation: u64,
    pending: Option<Ticket>,
    artifact: Option<Artifact>,
    review: Option<[u8; 32]>,
    review_info: Option<ReviewInfo>,
    reviewing: bool,
    review_offset: usize,
    status: Status,
    preview: Option<Session>,
    preview_access: PreviewAccess,
    active: bool,
    segmented: bool,
    data: data::State,
    logic: logic::State,
}
impl Editor {
    pub fn new(workspace: Workspace) -> Result<Self> {
        let viewport = ViewportMetrics {
            revision: 1,
            ..ViewportMetrics::legacy()
        };
        let layout = EditorLayout::new(viewport.width, viewport.height)?;
        let page = workspace.project().entry;
        let plan = Plan::prepare(workspace.project(), page, layout.canvas.w, layout.canvas.h)?;
        let tree = editing::outline(workspace.project(), page)?;
        Ok(Self {
            workspace,
            page,
            selected: None,
            panel: Panel::Canvas,
            mode: Mode::Inspect,
            viewport,
            hand: Hand::Right,
            reduced_motion: false,
            layout,
            plan,
            tree,
            menu: radial::Menu::new(),
            capture: None,
            menu_capture: None,
            node_offset: 0,
            label: Text::EMPTY,
            content: Text::EMPTY,
            field: Field::Label,
            field_dirty: false,
            generation: 1,
            epoch: 1,
            operation: 0,
            pending: None,
            artifact: None,
            review: None,
            review_info: None,
            reviewing: false,
            review_offset: 0,
            status: Status::Ready,
            preview: None,
            preview_access: PreviewAccess::Offline,
            active: true,
            segmented: false,
            data: data::State::new(),
            logic: logic::State::new(),
        })
    }
    pub fn new_with_epoch(workspace: Workspace, epoch: u64) -> Result<Self> {
        if epoch == 0 {
            return Err(Error::Invalid);
        }
        let mut editor = Self::new(workspace)?;
        editor.epoch = epoch;
        Ok(editor)
    }
    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }
    pub fn selected(&self) -> Option<Id> {
        self.selected
    }
    pub fn page(&self) -> Id {
        self.page
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    pub fn status(&self) -> Status {
        self.status
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn viewport(&self) -> ViewportMetrics {
        self.viewport
    }
    pub fn layout(&self) -> EditorLayout {
        self.layout
    }
    pub fn pending(&self) -> Option<Ticket> {
        self.pending
    }
    /// Autosave has no forged foreground ticket and cannot supersede a review.
    pub fn background_save(
        &mut self,
        revision: u64,
        result: core::result::Result<(), Failure>,
    ) -> Result<()> {
        if !self.active || revision != self.workspace.project().revision {
            return Err(Error::Stale);
        }
        if self.pending.is_none()
            && matches!(
                self.status,
                Status::Modified | Status::Ready | Status::Failed(Failure::Storage)
            )
        {
            self.status = match result {
                Ok(()) => Status::Ready,
                Err(failure) => Status::Failed(failure),
            };
            self.changed()?;
        }
        Ok(())
    }
    pub fn preview_mut(&mut self) -> Option<&mut Session> {
        self.preview.as_mut()
    }
    pub fn preview_context(&mut self) -> Option<(&Project, &mut Session)> {
        self.preview
            .as_mut()
            .map(|preview| (self.workspace.project(), preview))
    }
    pub fn refresh_preview_projection(&mut self) -> Result<()> {
        self.preview
            .as_mut()
            .ok_or(Error::Invalid)?
            .prepare_projection(self.viewport)?;
        self.changed()
    }
    pub fn preview_access(&self) -> PreviewAccess {
        self.preview_access
    }
    /// Called only after the service has admitted/revoked the exact preview.
    pub fn set_preview_online(&mut self, admitted: bool) -> Result<()> {
        if !self.active || self.mode != Mode::Preview {
            return Err(Error::Stale);
        }
        if admitted && self.preview_access != PreviewAccess::Requested {
            return Err(Error::Denied);
        }
        self.preview_access = if admitted {
            PreviewAccess::ReadOnly
        } else {
            PreviewAccess::Offline
        };
        self.changed()
    }
    /// Facts decoded by the trusted host from the verified, exact package.
    pub fn set_review_info(&mut self, info: ReviewInfo) -> Result<()> {
        if !self.active
            || self
                .pending
                .is_none_or(|ticket| ticket.operation != Operation::ReviewInstall)
            || self.artifact != Some(info.artifact)
            || info.artifact.revision != self.workspace.project().revision
            || info.version == 0
            || info.label.is_empty()
            || info.bundle.is_empty()
            || info.publisher == [0; 32]
        {
            return Err(Error::Stale);
        }
        self.review_info = Some(info);
        Ok(())
    }
    pub fn set_segmented(&mut self, enabled: bool) -> Result<()> {
        if self.segmented != enabled {
            self.segmented = enabled;
            self.node_offset = 0;
            self.capture = None;
            self.changed()?;
        }
        Ok(())
    }
    pub fn configure(
        &mut self,
        viewport: ViewportMetrics,
        hand: Hand,
        reduced_motion: bool,
        epoch: u64,
    ) -> Result<()> {
        viewport.validate().map_err(|_| Error::Invalid)?;
        if epoch == 0 || epoch < self.epoch {
            return Err(Error::Stale);
        }
        if epoch != self.epoch {
            return Err(Error::Denied);
        }
        let layout = EditorLayout::new(viewport.width, viewport.height)?;
        self.plan
            .reconfigure(&self.workspace, self.page, layout.canvas.w, layout.canvas.h)?;
        if let Some(preview) = &mut self.preview {
            preview.prepare_projection(viewport)?;
        }
        self.viewport = viewport;
        self.layout = layout;
        self.hand = hand;
        self.reduced_motion = reduced_motion;
        self.capture = None;
        self.menu_capture = None;
        self.menu.close();
        self.changed()
    }
    pub fn handle(&mut self, event: AppEvent) -> Result<Vec<Effect>> {
        let result = self.handle_ui(event);
        if self.active
            && let Err(error) = result
        {
            if !matches!(error, Error::Stale | Error::Busy)
                && self.pending.is_none()
                && self.data.error.is_none()
                && self.logic.error.is_none()
            {
                self.status = Status::Failed(match error {
                    Error::Denied => Failure::Denied,
                    Error::Unsupported => Failure::Unavailable,
                    _ => Failure::Invalid,
                });
            }
            // User input and model refusals are not service/presentation faults.
            // compose/publication and host I/O retain their own failure results.
            self.changed()?;
            return Ok(Vec::new());
        }
        result
    }
    fn handle_ui(&mut self, event: AppEvent) -> Result<Vec<Effect>> {
        if !self.active && !matches!(event, AppEvent::Stop | AppEvent::Suspend | AppEvent::Resume) {
            return Err(Error::Denied);
        }
        match event {
            AppEvent::ViewportChanged(viewport) => {
                self.configure(viewport, self.hand, self.reduced_motion, self.epoch)?;
                Ok(Vec::new())
            }
            AppEvent::Pointer(sample) => self.pointer(sample),
            AppEvent::Stop | AppEvent::Suspend => {
                self.active = false;
                self.capture = None;
                self.menu_capture = None;
                self.menu.close();
                self.label.clear();
                self.content.clear();
                self.data.clear();
                self.logic.clear();
                let mut effects = Vec::new();
                if let Some(ticket) = self.pending.take() {
                    effects.push(Effect::Cancel(ticket));
                }
                if let Some(review) = self.review.take() {
                    effects.push(Effect::CancelReview(review));
                }
                self.clear_review_info();
                self.reviewing = false;
                if self.preview_access != PreviewAccess::Offline {
                    effects.push(Effect::PreviewOnline(false));
                }
                self.preview_access = PreviewAccess::Offline;
                if self.preview.is_some() {
                    effects.push(Effect::StopPreview);
                }
                self.changed()?;
                Ok(effects)
            }
            AppEvent::Resume => {
                self.active = true;
                self.changed()?;
                Ok(Vec::new())
            }
            AppEvent::Back => {
                self.cancel_capture();
                // A navigation gesture cannot turn an admitted mutation into
                // a claimed cancellation or discard its exact receipt facts.
                if self.pending.is_some() {
                    return Ok(Vec::new());
                }
                if self.reviewing {
                    self.reviewing = false;
                    self.clear_review_info();
                    self.status = Status::Built;
                    self.changed()?;
                    Ok(self
                        .review
                        .take()
                        .map_or_else(Vec::new, |review| vec![Effect::CancelReview(review)]))
                } else if self.menu.open() {
                    self.menu.back();
                    self.changed()?;
                    Ok(Vec::new())
                } else if self.mode == Mode::Preview {
                    self.intent(Intent::LeavePreview)
                } else if (self.panel == Panel::Data && self.data.back())
                    || (self.panel == Panel::Logic && self.logic.back()?)
                {
                    self.changed()?;
                    Ok(Vec::new())
                } else {
                    if self.panel == Panel::Canvas && self.selected.is_none() {
                        return Ok(vec![Effect::ProjectBrowser]);
                    }
                    self.panel = Panel::Canvas;
                    self.selected = None;
                    self.changed()?;
                    Ok(Vec::new())
                }
            }
            event if self.mode == Mode::Preview => Ok(vec![Effect::PreviewEvent(event)]),
            AppEvent::TextChanged(id, text) => {
                if self.panel == Panel::Data {
                    return self.data_text(id, text);
                }
                if self.panel == Panel::Logic {
                    return self.logic_text(id, text);
                }
                if self.mode != Mode::Edit || self.selected.is_none() {
                    return Err(Error::Denied);
                }
                match id {
                    LABEL_FIELD if self.field == Field::Label => self.label = text,
                    CONTENT_FIELD if self.field == Field::Content => self.content = text,
                    _ => return Err(Error::Invalid),
                }
                self.field_dirty = true;
                self.changed()?;
                Ok(Vec::new())
            }
            AppEvent::Activate(id) => self.activate(id),
            _ => Ok(Vec::new()),
        }
    }
    pub fn intent(&mut self, intent: Intent) -> Result<Vec<Effect>> {
        if !self.active {
            return Err(Error::Denied);
        }
        if self.mode == Mode::Preview
            && !matches!(intent, Intent::LeavePreview | Intent::TogglePreviewOnline)
        {
            return Err(Error::Denied);
        }
        if self.reviewing
            && !matches!(
                intent,
                Intent::PageNodes(_) | Intent::Operation(Operation::Install)
            )
        {
            return Err(Error::Denied);
        }
        self.cancel_capture();
        match intent {
            Intent::Select(id) => self.select_node(id)?,
            Intent::Field(field) => {
                self.field = field;
                self.field_dirty = false;
            }
            Intent::Panel(panel) => {
                self.panel = panel;
                self.capture = None;
                self.menu.close();
            }
            Intent::ToggleEdit => {
                self.mode = if self.mode == Mode::Edit {
                    Mode::Inspect
                } else {
                    Mode::Edit
                };
                self.capture = None;
                self.menu.close();
            }
            Intent::Menu(level) => {
                self.menu.show(level, self.hand);
                self.capture = None;
                self.menu_capture = None;
            }
            Intent::CloseMenu => {
                self.menu.close();
                self.menu_capture = None;
            }
            Intent::MenuNext(delta) => self.menu.focus(delta),
            Intent::MenuChoose => {
                let action = self
                    .menu
                    .selected(self.selected.is_some())
                    .ok_or(Error::Invalid)?;
                return self.intent(action);
            }
            Intent::Preview => {
                let program = Program::compile(self.workspace.project().clone())?;
                let mut session = Session::new(program, self.generation, self.epoch, true)?;
                session.prepare_projection(self.viewport)?;
                self.preview = Some(session);
                self.preview_access = PreviewAccess::Offline;
                self.mode = Mode::Preview;
                self.menu.close();
                self.capture = None;
            }
            Intent::PreviewReadOnly => {
                self.intent(Intent::Preview)?;
                self.preview_access = PreviewAccess::Requested;
                return Ok(vec![Effect::PreviewOnline(true)]);
            }
            Intent::LeavePreview => {
                self.mode = Mode::Inspect;
                let mut effects = vec![Effect::StopPreview];
                if self.preview_access != PreviewAccess::Offline {
                    effects.push(Effect::PreviewOnline(false));
                }
                self.preview_access = PreviewAccess::Offline;
                self.changed()?;
                return Ok(effects);
            }
            Intent::TogglePreviewOnline => {
                if self.mode != Mode::Preview {
                    return Err(Error::Denied);
                }
                let enable = self.preview_access == PreviewAccess::Offline;
                self.preview_access = if enable {
                    PreviewAccess::Requested
                } else {
                    PreviewAccess::Offline
                };
                self.changed()?;
                return Ok(vec![Effect::PreviewOnline(enable)]);
            }
            Intent::Operation(operation) => return self.request(operation),
            Intent::PageNodes(delta) => {
                if self.reviewing {
                    let total = self.review_fact_count();
                    let rows = self.review_rows();
                    self.review_offset = if delta < 0 {
                        self.review_offset.saturating_sub(rows)
                    } else {
                        (self.review_offset + rows).min(total.saturating_sub(1) / rows * rows)
                    };
                    self.changed()?;
                    return Ok(Vec::new());
                }
                if self.panel == Panel::Data {
                    return self.data_intent(data::Intent::Page(delta));
                }
                if self.panel == Panel::Logic {
                    return self.logic_intent(logic::Intent::Page(delta));
                }
                let count = self.tree.len();
                let page = self.visible_nodes();
                self.node_offset = if delta < 0 {
                    self.node_offset.saturating_sub(page)
                } else {
                    (self.node_offset + page).min(count.saturating_sub(1) / page * page)
                };
            }
            Intent::PageProject(delta) => {
                let pages = &self.workspace.project().pages;
                let at = pages
                    .iter()
                    .position(|p| p.id == self.page)
                    .ok_or(Error::Invalid)?;
                let to = (at as i32 + i32::from(delta)).clamp(0, pages.len() as i32 - 1) as usize;
                self.page = pages[to].id;
                self.selected = None;
                self.node_offset = 0;
                self.prepare()?;
            }
            Intent::Data(intent) => return self.data_intent(intent),
            Intent::Logic(intent) => return self.logic_intent(intent),
            edit => return self.edit(edit),
        }
        self.changed()?;
        Ok(Vec::new())
    }
    fn select_node(&mut self, id: Id) -> Result<()> {
        let node = self
            .workspace
            .project()
            .nodes
            .iter()
            .find(|n| n.id == id)
            .ok_or(Error::Missing(id))?;
        self.selected = Some(id);
        self.label = node.label;
        self.content = Text::EMPTY;
        for (property, binding) in &node.properties {
            if *property == Property::Content
                && let Binding::Constant(Value::Text(text)) = binding
            {
                let mut end = text.len().min(96);
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                self.content = Text::new(&text[..end]).map_err(|_| Error::Invalid)?;
            }
        }
        self.field_dirty = false;
        self.capture = None;
        Ok(())
    }
    fn cancel_capture(&mut self) {
        self.capture = None;
        if let Some(capture) = self.menu_capture.take()
            && capture.drag_anchor
        {
            self.menu.anchor = capture.anchor;
        }
    }
    fn request(&mut self, operation: Operation) -> Result<Vec<Effect>> {
        if self.pending.is_some() {
            return Err(Error::Busy);
        }
        let artifact = self
            .artifact
            .filter(|a| a.revision == self.workspace.project().revision);
        if matches!(operation, Operation::ReviewInstall | Operation::Install) && artifact.is_none()
        {
            return Err(Error::Denied);
        }
        if operation == Operation::Install
            && (self.review.is_none()
                || self.review_info.is_none()
                || !self.reviewing
                || self.review_offset + self.review_rows() < self.review_fact_count())
        {
            return Err(Error::Denied);
        }
        let mut effects = Vec::new();
        if matches!(operation, Operation::Build | Operation::ReviewInstall) {
            if let Some(review) = self.review.take() {
                effects.push(Effect::CancelReview(review));
            }
            self.clear_review_info();
            self.reviewing = false;
        }
        self.operation = self.operation.checked_add(1).ok_or(Error::Capacity)?;
        let ticket = Ticket {
            generation: self.operation,
            epoch: self.epoch,
            project: self.workspace.project().id,
            revision: self.workspace.project().revision,
            operation,
        };
        self.pending = Some(ticket);
        self.status = Status::Pending(operation);
        self.menu.close();
        self.changed()?;
        effects.push(Effect::Operation {
            ticket,
            artifact,
            review: self.review,
        });
        Ok(effects)
    }
    pub fn complete(
        &mut self,
        ticket: Ticket,
        result: core::result::Result<Outcome, Failure>,
    ) -> Result<()> {
        if !self.active
            || self.pending != Some(ticket)
            || ticket.epoch != self.epoch
            || ticket.project != self.workspace.project().id
            || ticket.revision != self.workspace.project().revision
        {
            return Err(Error::Stale);
        }
        let status = match result {
            Err(failure) => Status::Failed(failure),
            Ok(Outcome::Saved) if ticket.operation == Operation::Save => Status::Ready,
            Ok(Outcome::Built(artifact))
                if ticket.operation == Operation::Build
                    && artifact.revision == ticket.revision
                    && artifact.digest != [0; 32] =>
            {
                self.artifact = Some(artifact);
                self.review = None;
                Status::Built
            }
            Ok(Outcome::Reviewed { artifact, review })
                if ticket.operation == Operation::ReviewInstall
                    && self.artifact == Some(artifact)
                    && review != [0; 32]
                    && self
                        .review_info
                        .is_some_and(|info| info.artifact == artifact) =>
            {
                self.review = Some(review);
                self.reviewing = true;
                self.review_offset = 0;
                Status::ReviewReady
            }
            Ok(Outcome::Installed {
                artifact,
                application,
                version,
            }) if ticket.operation == Operation::Install
                && self.artifact == Some(artifact)
                && self.review.is_some()
                && self.review_info.is_some_and(|info| {
                    info.version == version && info.application == application
                }) =>
            {
                Status::Installed
            }
            _ => return Err(Error::Invalid),
        };
        self.pending = None;
        if ticket.operation == Operation::Install {
            self.review = None;
            self.clear_review_info();
            self.reviewing = false;
        }
        self.status = status;
        self.changed()
    }
    pub fn preview_stopped(&mut self) {
        self.preview = None;
        self.preview_access = PreviewAccess::Offline;
        if self.mode == Mode::Preview {
            self.mode = Mode::Inspect;
        }
        let _ = self.changed();
    }
    pub(crate) fn clear_review_info(&mut self) {
        if let Some(info) = self.review_info.as_mut() {
            info.label.clear();
            info.bundle.clear();
            info.publisher.fill(0);
            info.artifact.digest.fill(0);
            info.version = 0;
        }
        self.review_info = None;
    }
    fn changed(&mut self) -> Result<()> {
        self.generation = self
            .generation
            .checked_add(1)
            .filter(|g| *g <= gen_app_contract::scene::segmented::GENERATION_MAX)
            .ok_or(Error::Capacity)?;
        Ok(())
    }
    fn visible_nodes(&self) -> usize {
        (if self.segmented { 8 } else { 4 })
            .min(usize::from(self.layout.tree.h / 44))
            .max(1)
    }
    fn canvas_limit(&self) -> usize {
        if self.segmented { 24 } else { 4 }
    }
    fn prepare(&mut self) -> Result<()> {
        self.plan = Plan::prepare(
            self.workspace.project(),
            self.page,
            self.layout.canvas.w,
            self.layout.canvas.h,
        )?;
        self.tree = editing::outline(self.workspace.project(), self.page)?;
        self.node_offset = self
            .node_offset
            .min(self.tree.len().saturating_sub(1) / self.visible_nodes() * self.visible_nodes());
        Ok(())
    }
    fn activate(&mut self, id: u16) -> Result<Vec<Effect>> {
        if self.panel == Panel::Data && id >= 4000 {
            return self.data_activate(id);
        }
        if self.panel == Panel::Logic && id >= 5000 {
            return self.logic_activate(id);
        }
        let intent = match id {
            1 => Intent::ToggleEdit,
            2 => Intent::Undo,
            3 => Intent::Redo,
            4 => Intent::Preview,
            5 => Intent::Menu(radial::Level::Project),
            6 => Intent::Menu(radial::Level::Root),
            20 => Intent::Panel(Panel::Canvas),
            21 => Intent::Panel(Panel::Tree),
            22 => Intent::Panel(Panel::Properties),
            23 => Intent::Panel(Panel::Data),
            24 => Intent::Panel(Panel::Logic),
            30 => Intent::PageNodes(-1),
            31 => Intent::PageNodes(1),
            32 => Intent::PageProject(-1),
            33 => Intent::PageProject(1),
            34 => Intent::ApplyProperties,
            35 => Intent::Field(Field::Label),
            36 => Intent::Field(Field::Content),
            37 => Intent::Operation(Operation::Install),
            38 => return self.handle(AppEvent::Back),
            39 => Intent::TogglePreviewOnline,
            40 => Intent::CloseMenu,
            41 => Intent::MenuChoose,
            900..=905 => self
                .menu
                .action((id - 900) as usize, self.selected.is_some())
                .ok_or(Error::Invalid)?,
            SELECT_BASE..=123 => {
                let node = self
                    .tree
                    .get(self.node_offset + usize::from(id - SELECT_BASE))
                    .ok_or(Error::Invalid)?;
                Intent::Select(node.id)
            }
            _ => return Err(Error::Invalid),
        };
        self.intent(intent)
    }
    pub fn pointer(&mut self, sample: PointerSample) -> Result<Vec<Effect>> {
        sample.validate().map_err(|_| Error::Invalid)?;
        if !self.active || sample.viewport_revision != self.viewport.revision {
            return Err(Error::Stale);
        }
        if self.menu.open() {
            return self.menu_pointer(sample);
        }
        if sample.node != CANVAS_NODE || self.mode != Mode::Edit {
            return Ok(Vec::new());
        }
        match sample.phase {
            PointerPhase::Down => {
                if sample.scene_generation != self.generation
                    || !self.layout.canvas.contains(sample.x, sample.y)
                {
                    return Err(Error::Stale);
                }
                let x = (sample.x - i32::from(self.layout.canvas.x)) as u16;
                let y = (sample.y - i32::from(self.layout.canvas.y)) as u16;
                let placed = self
                    .plan
                    .nodes()
                    .iter()
                    .take(self.canvas_limit())
                    .rev()
                    .find(|n| Rect::from(n.bounds).contains(i32::from(x), i32::from(y)))
                    .copied();
                let Some(placed) = placed else {
                    self.selected = None;
                    return Ok(Vec::new());
                };
                self.select_node(placed.id)?;
                let node = self
                    .workspace
                    .project()
                    .nodes
                    .iter()
                    .find(|n| n.id == placed.id)
                    .ok_or(Error::Invalid)?;
                {
                    let parent = node.parent.unwrap_or(node.id);
                    let bounds = self
                        .plan
                        .nodes()
                        .iter()
                        .find(|p| p.id == parent)
                        .ok_or(Error::Invalid)?
                        .bounds;
                    self.capture = Some(Capture {
                        pointer: sample.pointer,
                        node: placed.id,
                        parent,
                        revision: self.workspace.project().revision,
                        page: self.page,
                        generation: sample.scene_generation,
                        viewport: sample.viewport_revision,
                        start: [sample.x, sample.y],
                        current: [sample.x, sample.y],
                        bounds: Rect::from(placed.bounds),
                        parent_bounds: Rect::from(bounds),
                        placement: node.placement,
                        started: sample.timestamp,
                        moved: false,
                    });
                    if node.parent.is_none() {
                        self.selected = None;
                    }
                }
            }
            PointerPhase::Cancel => {
                self.capture = None;
                self.changed()?;
            }
            PointerPhase::Move | PointerPhase::Up => {
                let Some(mut capture) = self.capture else {
                    return Ok(Vec::new());
                };
                if sample.pointer != capture.pointer
                    || sample.viewport_revision != capture.viewport
                    || sample.scene_generation != capture.generation
                    || self.workspace.project().revision != capture.revision
                    || self.page != capture.page
                {
                    self.capture = None;
                    return Err(Error::Stale);
                }
                if sample.timestamp < capture.started {
                    self.capture = None;
                    return Err(Error::Stale);
                }
                capture.current = [sample.x, sample.y];
                capture.moved |= (sample.x - capture.start[0])
                    .unsigned_abs()
                    .max((sample.y - capture.start[1]).unsigned_abs())
                    > 8;
                if sample.phase == PointerPhase::Up {
                    self.capture = None;
                    if capture.moved {
                        if capture.placement == Placement::Root {
                            self.changed()?;
                            return Ok(Vec::new());
                        }
                        return self.finish_drag(capture);
                    }
                    if sample.timestamp - capture.started >= 450 {
                        self.menu.anchor_at(
                            sample.x,
                            sample.y,
                            self.viewport.width,
                            self.viewport.height,
                        );
                        self.menu.show(radial::Level::Root, self.hand);
                    }
                    self.changed()?;
                } else {
                    self.capture = Some(capture);
                }
            }
        }
        Ok(Vec::new())
    }
    fn menu_pointer(&mut self, sample: PointerSample) -> Result<Vec<Effect>> {
        if sample.phase == PointerPhase::Cancel {
            if let Some(capture) = self.menu_capture.take() {
                self.menu.anchor = capture.anchor;
            }
            self.menu.hover = None;
            self.changed()?;
            return Ok(Vec::new());
        }
        if sample.node != RADIAL_NODE {
            return Ok(Vec::new());
        }
        let geometry = self
            .menu
            .geometry(self.viewport.width, self.viewport.height, self.hand);
        if sample.phase == PointerPhase::Down {
            if sample.scene_generation != self.generation {
                return Err(Error::Stale);
            }
            let index = geometry.hit(sample.x, sample.y);
            self.menu_capture = Some(MenuCapture {
                pointer: sample.pointer,
                generation: sample.scene_generation,
                viewport: sample.viewport_revision,
                started: sample.timestamp,
                index,
                anchor: self.menu.anchor,
                drag_anchor: index.is_none()
                    && (sample.x - geometry.center[0]).unsigned_abs() <= 40
                    && (sample.y - geometry.center[1]).unsigned_abs() <= 40,
            });
            self.menu.hover = index;
            return Ok(Vec::new());
        }
        let Some(capture) = self.menu_capture else {
            return Ok(Vec::new());
        };
        if capture.pointer != sample.pointer
            || capture.generation != sample.scene_generation
            || capture.viewport != sample.viewport_revision
            || sample.timestamp < capture.started
        {
            self.menu_capture = None;
            return Err(Error::Stale);
        }
        if capture.drag_anchor {
            self.menu.anchor_at(
                sample.x,
                sample.y,
                self.viewport.width,
                self.viewport.height,
            );
        } else {
            self.menu.hover = geometry.hit(sample.x, sample.y);
        }
        if sample.phase == PointerPhase::Up {
            self.menu_capture = None;
            if !capture.drag_anchor
                && geometry.hit(sample.x, sample.y) == capture.index
                && let Some(at) = capture.index
            {
                let action = self
                    .menu
                    .action(at, self.selected.is_some())
                    .ok_or(Error::Invalid)?;
                return self.intent(action);
            }
            self.menu.hover = None;
            self.changed()?;
        }
        Ok(Vec::new())
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.label.clear();
        self.content.clear();
        self.data.clear();
        self.logic.clear();
        self.clear_review_info();
    }
}
