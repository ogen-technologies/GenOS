//! Native controller/branch authoring, using the same commands as AI patches.
use super::*;
mod presentation;
use gen_uix::{Bounds as B, Symbol, TextStyle as T, Tone, View};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StepKind {
    Set,
    Request,
    Call,
    Navigate,
    Notify,
    Delay,
    Condition,
    Parallel,
}
impl StepKind {
    const ALL: [Self; 8] = [
        Self::Set,
        Self::Request,
        Self::Call,
        Self::Navigate,
        Self::Notify,
        Self::Delay,
        Self::Condition,
        Self::Parallel,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Set => "Définir une mémoire",
            Self::Request => "Exécuter une requête",
            Self::Call => "Appeler un contrôleur",
            Self::Navigate => "Changer de page",
            Self::Notify => "Publier une notification",
            Self::Delay => "Attendre une échéance",
            Self::Condition => "Si / sinon",
            Self::Parallel => "En parallèle",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Arm {
    WhenTrue,
    WhenFalse,
    Parallel,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum Field {
    Name,
    Target,
    ValueMode,
    Value,
    Title,
    Delay,
    Provider,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Intent {
    New,
    Select(Id),
    Append(StepKind),
    SelectStep(usize),
    Set(Field, Text<96>),
    Cycle(Field),
    RemoveStep,
    MoveStep(i8),
    OpenBranch(Arm),
    BackBranch,
    Apply,
    Cancel,
    Page(i8),
    AssignSelectedNode,
    UnassignSelectedNode,
}
#[derive(Clone, Copy)]
struct Branch {
    index: usize,
    arm: Arm,
}
pub(crate) struct State {
    draft: Option<Controller>,
    revision: u64,
    path: Vec<Branch>,
    selected: Option<usize>,
    offset: usize,
    field_offset: usize,
    picking: bool,
    renaming: bool,
    tools: bool,
    pub(super) error: Option<Error>,
}
impl State {
    pub fn new() -> Self {
        Self {
            draft: None,
            revision: 0,
            path: Vec::new(),
            selected: None,
            offset: 0,
            field_offset: 0,
            picking: false,
            renaming: false,
            tools: false,
            error: None,
        }
    }
    pub fn clear(&mut self) {
        if let Some(draft) = &mut self.draft {
            draft.name.clear();
            wipe(&mut draft.steps);
        }
        self.draft = None;
        self.path.clear();
        self.selected = None;
        self.offset = 0;
        self.field_offset = 0;
        self.picking = false;
        self.renaming = false;
        self.tools = false;
        self.error = None;
    }
    pub(super) fn back(&mut self) -> Result<bool> {
        if self.tools || self.picking || self.renaming {
            self.tools = false;
            self.picking = false;
            self.renaming = false;
            Ok(true)
        } else if let Some(branch) = self.path.pop() {
            self.selected = Some(branch.index);
            self.field_offset = 0;
            Ok(true)
        } else if self.selected.is_some() {
            self.selected = None;
            Ok(true)
        } else if self.draft.is_some() {
            self.clear();
            Ok(true)
        } else {
            Ok(false)
        }
    }
}
fn wipe(steps: &mut [Step]) {
    for step in steps {
        match step {
            Step::Set { value, .. } => wipe_binding(value),
            Step::Notify { title, body } => {
                title.clear();
                wipe_binding(body);
            }
            Step::Condition {
                value,
                when_true,
                when_false,
            } => {
                wipe_binding(value);
                wipe(when_true);
                wipe(when_false);
            }
            Step::Parallel(values) => wipe(values),
            _ => {}
        }
    }
}
fn wipe_binding(binding: &mut Binding) {
    if let Binding::Constant(value) = binding {
        value.erase();
    }
}
fn current<'a>(controller: &'a Controller, path: &[Branch]) -> Result<&'a [Step]> {
    let mut steps = controller.steps.as_slice();
    for branch in path {
        steps = match (steps.get(branch.index).ok_or(Error::Invalid)?, branch.arm) {
            (Step::Condition { when_true, .. }, Arm::WhenTrue) => when_true,
            (Step::Condition { when_false, .. }, Arm::WhenFalse) => when_false,
            (Step::Parallel(values), Arm::Parallel) => values,
            _ => return Err(Error::Invalid),
        };
    }
    Ok(steps)
}
fn current_mut<'a>(controller: &'a mut Controller, path: &[Branch]) -> Result<&'a mut Vec<Step>> {
    let mut steps = &mut controller.steps;
    for branch in path {
        steps = match (
            steps.get_mut(branch.index).ok_or(Error::Invalid)?,
            branch.arm,
        ) {
            (Step::Condition { when_true, .. }, Arm::WhenTrue) => when_true,
            (Step::Condition { when_false, .. }, Arm::WhenFalse) => when_false,
            (Step::Parallel(values), Arm::Parallel) => values,
            _ => return Err(Error::Invalid),
        };
    }
    Ok(steps)
}
fn step_kind(step: &Step) -> StepKind {
    match step {
        Step::Set { .. } => StepKind::Set,
        Step::Request(_) => StepKind::Request,
        Step::Call(_) => StepKind::Call,
        Step::Navigate(_) => StepKind::Navigate,
        Step::Notify { .. } => StepKind::Notify,
        Step::Delay(_) => StepKind::Delay,
        Step::Condition { .. } => StepKind::Condition,
        Step::Parallel(_) => StepKind::Parallel,
    }
}
fn fields(step: &Step) -> &'static [Field] {
    use self::Field::*;
    match step {
        Step::Set { .. } => &[Target, ValueMode, Value],
        Step::Request(_) | Step::Call(_) | Step::Navigate(_) => &[Target],
        Step::Notify { .. } => &[Title, ValueMode, Value],
        Step::Delay(_) => &[Delay],
        Step::Condition { .. } => &[ValueMode, Value],
        Step::Parallel(_) => &[],
    }
}
fn default_step(kind: StepKind, p: &Project, controller: Id) -> Result<Step> {
    Ok(match kind {
        StepKind::Set => {
            let memory = p.memories.first().ok_or(Error::Missing(Id(0)))?;
            Step::Set {
                memory: memory.id,
                value: Binding::Constant(memory.initial.clone()),
            }
        }
        StepKind::Request => Step::Request(p.requests.first().ok_or(Error::Missing(Id(0)))?.id),
        StepKind::Call => Step::Call(
            p.controllers
                .iter()
                .find(|c| c.id != controller)
                .ok_or(Error::Missing(Id(0)))?
                .id,
        ),
        StepKind::Navigate => Step::Navigate(p.entry),
        StepKind::Notify => Step::Notify {
            title: Text::literal("Information"),
            body: Binding::Constant(Value::Text(alloc::string::String::new())),
        },
        StepKind::Delay => Step::Delay(250),
        StepKind::Condition => Step::Condition {
            value: Binding::Constant(Value::Boolean(true)),
            when_true: Vec::new(),
            when_false: Vec::new(),
        },
        StepKind::Parallel => Step::Parallel(vec![Step::Notify {
            title: Text::literal("Information"),
            body: Binding::Constant(Value::Text(alloc::string::String::new())),
        }]),
    })
}
fn next(current: Id, ids: impl Iterator<Item = Id> + Clone) -> Result<Id> {
    let count = ids.clone().count();
    if count == 0 {
        return Err(Error::Missing(Id(0)));
    }
    ids.clone()
        .nth(
            ids.clone()
                .position(|id| id == current)
                .map_or(0, |index| (index + 1) % count),
        )
        .ok_or(Error::Invalid)
}
impl Editor {
    fn logic_rows(&self) -> usize {
        usize::from(self.work_rect().h.saturating_sub(48) / 60)
            .clamp(1, if self.segmented { 8 } else { 5 })
    }
    fn selected_step(&self) -> Result<&Step> {
        current(
            self.logic.draft.as_ref().ok_or(Error::Invalid)?,
            &self.logic.path,
        )?
        .get(self.logic.selected.ok_or(Error::Invalid)?)
        .ok_or(Error::Invalid)
    }
    pub(crate) fn logic_intent(&mut self, intent: Intent) -> Result<Vec<Effect>> {
        let result = self.logic_action(intent);
        self.logic.error = result.as_ref().err().copied();
        if result.is_err() {
            let _ = self.changed();
        }
        result
    }
    fn logic_action(&mut self, intent: Intent) -> Result<Vec<Effect>> {
        if !self.active {
            return Err(Error::Denied);
        }
        if !matches!(
            intent,
            Intent::Select(_)
                | Intent::SelectStep(_)
                | Intent::Cancel
                | Intent::Page(_)
                | Intent::BackBranch
                | Intent::OpenBranch(_)
        ) && self.mode != Mode::Edit
        {
            return Err(Error::Denied);
        }
        let p = self.workspace.project();
        match intent {
            Intent::New => {
                let id = p.next_id()?;
                self.logic.clear();
                self.logic.revision = p.revision;
                self.logic.draft = Some(Controller {
                    id,
                    provider: p.providers.first().ok_or(Error::Invalid)?.id,
                    name: Text::literal("Nouveau contrôleur"),
                    steps: Vec::new(),
                });
            }
            Intent::Select(id) => {
                let draft = p
                    .controllers
                    .iter()
                    .find(|c| c.id == id)
                    .ok_or(Error::Missing(id))?
                    .clone();
                self.logic.clear();
                self.logic.revision = p.revision;
                self.logic.draft = Some(draft);
            }
            Intent::Append(kind) => {
                let draft = self.logic.draft.as_mut().ok_or(Error::Invalid)?;
                let step = default_step(kind, p, draft.id)?;
                let steps = current_mut(draft, &self.logic.path)?;
                if steps.len() >= STEP_LIMIT {
                    return Err(Error::Capacity);
                }
                if self
                    .logic
                    .path
                    .last()
                    .is_some_and(|b| b.arm == Arm::Parallel)
                    && (steps.len() >= 4 || !matches!(kind, StepKind::Request | StepKind::Notify))
                {
                    return Err(Error::Denied);
                }
                steps.push(step);
                self.logic.selected = Some(steps.len() - 1);
                self.logic.field_offset = 0;
                self.logic.picking = false;
            }
            Intent::SelectStep(index) => {
                if current(
                    self.logic.draft.as_ref().ok_or(Error::Invalid)?,
                    &self.logic.path,
                )?
                .get(index)
                .is_none()
                {
                    return Err(Error::Invalid);
                }
                self.logic.selected = Some(index);
                self.logic.field_offset = 0;
                self.logic.picking = false;
                self.logic.renaming = false;
            }
            Intent::Set(field, text) => {
                let draft = self.logic.draft.as_mut().ok_or(Error::Invalid)?;
                if field == Field::Name {
                    draft.name = Text::new(text.as_str()).map_err(|_| Error::Capacity)?;
                } else {
                    let step = current_mut(draft, &self.logic.path)?
                        .get_mut(self.logic.selected.ok_or(Error::Invalid)?)
                        .ok_or(Error::Invalid)?;
                    match (step, field) {
                        (
                            Step::Set { value, .. }
                            | Step::Notify { body: value, .. }
                            | Step::Condition { value, .. },
                            Field::Value,
                        ) => data::set_binding(value, text.as_str())?,
                        (Step::Notify { title, .. }, Field::Title) => {
                            *title = Text::new(text.as_str()).map_err(|_| Error::Capacity)?
                        }
                        (Step::Delay(value), Field::Delay) => {
                            *value = text.as_str().parse().map_err(|_| Error::Type)?
                        }
                        _ => return Err(Error::Invalid),
                    }
                }
            }
            Intent::Cycle(field) => {
                let draft = self.logic.draft.as_mut().ok_or(Error::Invalid)?;
                if field == Field::Provider {
                    draft.provider =
                        next(draft.provider, p.providers.iter().map(|value| value.id))?;
                    self.changed()?;
                    return Ok(Vec::new());
                }
                let controller = draft.id;
                let step = current_mut(draft, &self.logic.path)?
                    .get_mut(self.logic.selected.ok_or(Error::Invalid)?)
                    .ok_or(Error::Invalid)?;
                match (step, field) {
                    (Step::Set { memory, value }, Field::Target) => {
                        *memory = next(*memory, p.memories.iter().map(|m| m.id))?;
                        *value = Binding::Constant(
                            p.memories
                                .iter()
                                .find(|m| m.id == *memory)
                                .ok_or(Error::Invalid)?
                                .initial
                                .clone(),
                        );
                    }
                    (Step::Request(id), Field::Target) => {
                        *id = next(*id, p.requests.iter().map(|r| r.id))?
                    }
                    (Step::Call(id), Field::Target) => {
                        *id = next(
                            *id,
                            p.controllers
                                .iter()
                                .filter(|c| c.id != controller)
                                .map(|c| c.id),
                        )?
                    }
                    (Step::Navigate(id), Field::Target) => {
                        *id = next(*id, p.pages.iter().map(|p| p.id))?
                    }
                    (
                        Step::Set { value, .. } | Step::Notify { body: value, .. },
                        Field::ValueMode,
                    ) => data::cycle_binding(value, p)?,
                    (Step::Condition { value, .. }, Field::ValueMode) => {
                        *value = match value {
                            Binding::Constant(_) => Binding::Source {
                                memory: p
                                    .memories
                                    .iter()
                                    .find(|m| m.kind == ValueType::Boolean)
                                    .ok_or(Error::Missing(Id(0)))?
                                    .id,
                                path: Vec::new(),
                            },
                            Binding::Source { memory, .. } => {
                                Binding::Formula(alloc::format!("${}", memory.0))
                            }
                            Binding::Formula(_) => Binding::Constant(Value::Boolean(true)),
                        };
                    }
                    _ => return Err(Error::Invalid),
                }
            }
            Intent::RemoveStep => {
                let steps = current_mut(
                    self.logic.draft.as_mut().ok_or(Error::Invalid)?,
                    &self.logic.path,
                )?;
                let index = self.logic.selected.ok_or(Error::Invalid)?;
                if index >= steps.len() {
                    return Err(Error::Invalid);
                }
                wipe(core::slice::from_mut(&mut steps[index]));
                steps.remove(index);
                self.logic.selected = None;
            }
            Intent::MoveStep(delta) => {
                let steps = current_mut(
                    self.logic.draft.as_mut().ok_or(Error::Invalid)?,
                    &self.logic.path,
                )?;
                let index = self.logic.selected.ok_or(Error::Invalid)?;
                let to = (index as i32 + i32::from(delta))
                    .clamp(0, steps.len().saturating_sub(1) as i32)
                    as usize;
                let step = steps.remove(index);
                steps.insert(to, step);
                self.logic.selected = Some(to);
            }
            Intent::OpenBranch(arm) => {
                if self.logic.path.len() >= DEPTH_LIMIT {
                    return Err(Error::Capacity);
                }
                match (self.selected_step()?, arm) {
                    (Step::Condition { .. }, Arm::WhenTrue | Arm::WhenFalse)
                    | (Step::Parallel(_), Arm::Parallel) => {}
                    _ => return Err(Error::Invalid),
                }
                self.logic.path.push(Branch {
                    index: self.logic.selected.ok_or(Error::Invalid)?,
                    arm,
                });
                self.logic.selected = None;
                self.logic.offset = 0;
                self.logic.field_offset = 0;
            }
            Intent::BackBranch => {
                if let Some(branch) = self.logic.path.pop() {
                    self.logic.selected = Some(branch.index);
                    self.logic.field_offset = 0;
                } else {
                    self.logic.selected = None;
                    self.logic.picking = false;
                    self.logic.renaming = false;
                }
            }
            Intent::Page(delta) => {
                let rows = self.logic_rows();
                let count = if self.logic.tools {
                    self.logic_tools()?.iter().flatten().count()
                } else if self.logic.renaming {
                    2
                } else if self.logic.picking {
                    8
                } else if self.logic.draft.is_none() {
                    p.controllers.len()
                } else if self.logic.selected.is_some() {
                    fields(self.selected_step()?).len()
                } else {
                    current(
                        self.logic.draft.as_ref().ok_or(Error::Invalid)?,
                        &self.logic.path,
                    )?
                    .len()
                };
                let position =
                    if self.logic.selected.is_some() && !self.logic.renaming && !self.logic.tools {
                        &mut self.logic.field_offset
                    } else {
                        &mut self.logic.offset
                    };
                *position = if delta < 0 {
                    position.saturating_sub(rows)
                } else {
                    (*position + rows).min(count.saturating_sub(1) / rows * rows)
                };
            }
            Intent::Apply => {
                if self.logic.revision != p.revision {
                    return Err(Error::Stale);
                }
                let controller = self.logic.draft.as_ref().ok_or(Error::Invalid)?.clone();
                if controller.name.as_str().trim().is_empty() {
                    return Err(Error::Invalid);
                }
                self.workspace
                    .apply(p.revision, &[Command::SetController(controller)])?;
                self.logic.clear();
                return self.edited();
            }
            Intent::Cancel => self.logic.clear(),
            Intent::AssignSelectedNode | Intent::UnassignSelectedNode => {
                let node = self.selected.ok_or(Error::Invalid)?;
                let action = if intent == Intent::AssignSelectedNode {
                    Some(self.logic.draft.as_ref().ok_or(Error::Invalid)?.id)
                } else {
                    None
                };
                if intent == Intent::AssignSelectedNode {
                    if self.logic.revision != p.revision {
                        return Err(Error::Stale);
                    }
                    let controller = self.logic.draft.as_ref().ok_or(Error::Invalid)?.clone();
                    self.workspace.apply(
                        p.revision,
                        &[
                            Command::SetController(controller),
                            Command::SetAction { node, action },
                        ],
                    )?;
                    self.logic.clear();
                    return self.edited();
                }
                return self.apply_commands(p.revision, &[Command::SetAction { node, action }]);
            }
        }
        self.changed()?;
        Ok(Vec::new())
    }
    pub(crate) fn logic_text(&mut self, id: u16, text: Text<96>) -> Result<Vec<Effect>> {
        let field = if id == 5100 {
            Field::Name
        } else {
            fields(self.selected_step()?)
                .iter()
                .copied()
                .find(|f| 5100 + *f as u16 == id)
                .ok_or(Error::Invalid)?
        };
        self.logic_intent(Intent::Set(field, text))
    }
    pub(crate) fn logic_activate(&mut self, id: u16) -> Result<Vec<Effect>> {
        let intent = match id {
            5000 => {
                if self.logic.draft.is_none() {
                    return Err(Error::Invalid);
                }
                self.logic.renaming = !self.logic.renaming;
                self.logic.picking = false;
                self.logic.offset = 0;
                self.changed()?;
                return Ok(Vec::new());
            }
            5001 => Intent::New,
            5002 => Intent::Apply,
            5003 => Intent::Cancel,
            5004 => {
                self.logic.selected = None;
                self.logic.field_offset = 0;
                self.logic.picking = false;
                self.logic.renaming = false;
                self.changed()?;
                return Ok(Vec::new());
            }
            5005 => {
                self.logic.selected = None;
                self.logic.picking = true;
                self.logic.offset = 0;
                self.logic.renaming = false;
                self.changed()?;
                return Ok(Vec::new());
            }
            5006 => Intent::RemoveStep,
            5007 => Intent::MoveStep(-1),
            5008 => Intent::MoveStep(1),
            5009 => Intent::BackBranch,
            5010 => Intent::OpenBranch(Arm::WhenTrue),
            5011 => Intent::OpenBranch(Arm::WhenFalse),
            5012 => Intent::OpenBranch(Arm::Parallel),
            5013 => Intent::AssignSelectedNode,
            5014 => Intent::UnassignSelectedNode,
            5015 => {
                self.logic.tools = true;
                self.logic.offset = 0;
                self.changed()?;
                return Ok(Vec::new());
            }
            5016 => {
                self.logic.tools = false;
                self.changed()?;
                return Ok(Vec::new());
            }
            5206 => Intent::Cycle(Field::Provider),
            5030..=5037 => Intent::Append(StepKind::ALL[usize::from(id - 5030)]),
            5050..=5057 => {
                let index = self.logic.offset + usize::from(id - 5050);
                if self.logic.draft.is_some() {
                    Intent::SelectStep(index)
                } else {
                    Intent::Select(
                        self.workspace
                            .project()
                            .controllers
                            .get(index)
                            .ok_or(Error::Invalid)?
                            .id,
                    )
                }
            }
            5201..=5205 => Intent::Cycle(
                *fields(self.selected_step()?)
                    .iter()
                    .find(|f| 5200 + **f as u16 == id)
                    .ok_or(Error::Invalid)?,
            ),
            _ => return Err(Error::Invalid),
        };
        self.logic.tools = false;
        self.logic_intent(intent)
    }
    fn logic_tools(&self) -> Result<[Option<(u16, &'static str)>; 6]> {
        let mut tools = [
            Some((5006, "Supprimer cette étape")),
            Some((5007, "Déplacer avant")),
            Some((5008, "Déplacer après")),
            None,
            None,
            Some((5016, "Revenir aux paramètres")),
        ];
        if self.mode != Mode::Edit {
            tools[..3].fill(None);
        }
        match self.selected_step()? {
            Step::Condition { .. } => {
                tools[3] = Some((5010, "Étapes si vrai"));
                tools[4] = Some((5011, "Étapes sinon"));
            }
            Step::Parallel(_) => tools[3] = Some((5012, "Branches parallèles")),
            _ => {}
        }
        Ok(tools)
    }
}
