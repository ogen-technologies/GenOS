//! Borrowed native scene projection; no document mutation or service calls.
use super::*;
impl Editor {
    pub(crate) fn draw_logic(&self, view: &mut View<'_>) -> Result<()> {
        let mut r = self.work_rect();
        if r.w > 720 {
            r.x += (r.w - 720) / 2;
            r.w = 720;
        }
        view.text(
            B::new(r.x, r.y, r.w - 100, 40),
            self.logic
                .draft
                .as_ref()
                .map_or("Contrôleurs", |c| c.name.as_str()),
            T::Section,
        );
        if self.logic.draft.is_some() {
            view.action(
                5000,
                B::new(r.x + r.w - 92, r.y, 44, 44),
                Symbol::Note,
                Tone::Quiet,
                "Renommer le contrôleur",
            );
            if self.mode == Mode::Edit {
                view.action(
                    5002,
                    B::new(r.x + r.w - 44, r.y, 44, 44),
                    Symbol::Check,
                    Tone::Accent,
                    "Valider ce contrôleur",
                );
            }
        } else if self.mode == Mode::Edit {
            view.action(
                5001,
                B::new(r.x + r.w - 44, r.y, 44, 44),
                Symbol::Plus,
                Tone::Accent,
                "Créer un contrôleur",
            );
        }
        let y = r.y + 48;
        let total;
        let mut offset = self.logic.offset;
        if self.logic.tools {
            let tools = self.logic_tools()?;
            total = tools.iter().flatten().count();
            for (index, (id, label)) in tools
                .iter()
                .flatten()
                .skip(offset)
                .take(self.logic_rows())
                .enumerate()
            {
                view.row(
                    *id,
                    B::new(r.x, y + index as u16 * 60, r.w, 44),
                    Symbol::Note,
                    label,
                );
            }
        } else if self.logic.renaming {
            total = 2;
            let draft = self.logic.draft.as_ref().ok_or(Error::Invalid)?;
            for (index, field) in [Field::Name, Field::Provider]
                .iter()
                .skip(offset)
                .take(self.logic_rows())
                .enumerate()
            {
                let bounds = B::new(r.x, y + index as u16 * 60, r.w, 44);
                let text = if *field == Field::Name {
                    draft.name.as_str()
                } else {
                    self.workspace
                        .project()
                        .providers
                        .iter()
                        .find(|p| p.id == draft.provider)
                        .ok_or(Error::Invalid)?
                        .name
                        .as_str()
                };
                if self.mode != Mode::Edit {
                    view.text(bounds, text, T::Body);
                } else if *field == Field::Name {
                    view.input(5100, bounds, text);
                } else {
                    view.row(5206, bounds, Symbol::Compass, text);
                }
            }
        } else if self.logic.picking {
            total = 8;
            for (index, kind) in StepKind::ALL
                .iter()
                .skip(self.logic.offset)
                .take(self.logic_rows())
                .enumerate()
            {
                view.row(
                    5030 + self.logic.offset as u16 + index as u16,
                    B::new(r.x, y + index as u16 * 60, r.w, 44),
                    Symbol::Plus,
                    kind.label(),
                );
            }
        } else if let Some(draft) = &self.logic.draft {
            if let Some(selected) = self.logic.selected {
                let step = current(draft, &self.logic.path)?
                    .get(selected)
                    .ok_or(Error::Invalid)?;
                let list = fields(step);
                offset = self.logic.field_offset;
                total = list.len();
                for (index, field) in list.iter().skip(offset).take(self.logic_rows()).enumerate() {
                    let top = y + index as u16 * 60;
                    view.text(
                        B::new(r.x, top, r.w, 16),
                        match field {
                            Field::Name => "Nom",
                            Field::Target => "Destination",
                            Field::ValueMode => "Source de la valeur",
                            Field::Value => "Valeur ou formule",
                            Field::Title => "Titre de la notification",
                            Field::Delay => "Délai en millisecondes",
                            Field::Provider => "Source du contrôleur",
                        },
                        T::Caption,
                    );
                    let mut label = labels::Label::new();
                    let editable = self.logic_value(step, *field, &mut label)?;
                    if self.mode == Mode::Edit && editable {
                        view.input(
                            5100 + *field as u16,
                            B::new(r.x, top + 16, r.w, 44),
                            label.text(),
                        );
                    } else if self.mode == Mode::Edit
                        && matches!(field, Field::Target | Field::ValueMode)
                    {
                        view.row(
                            5200 + *field as u16,
                            B::new(r.x, top + 16, r.w, 44),
                            Symbol::Arrow,
                            label.text(),
                        );
                    } else {
                        view.text(B::new(r.x, top + 16, r.w, 44), label.text(), T::Body);
                    }
                }
                view.button(
                    5015,
                    B::new(r.x + 52, self.layout.previous.y, r.w - 104, 44),
                    "Organiser cette étape",
                );
                view.action(
                    5004,
                    B::new(r.x, self.layout.previous.y, 44, 44),
                    Symbol::Note,
                    Tone::Quiet,
                    "Revenir aux étapes",
                );
            } else {
                let steps = current(draft, &self.logic.path)?;
                total = steps.len();
                if steps.is_empty() {
                    view.text(
                        B::new(r.x, y, r.w, 60),
                        "Aucune étape. Ajoutez une action typée pour définir ce comportement.",
                        T::Muted,
                    );
                }
                for (index, step) in steps
                    .iter()
                    .skip(offset)
                    .take(self.logic_rows())
                    .enumerate()
                {
                    view.row(
                        5050 + index as u16,
                        B::new(r.x, y + index as u16 * 60, r.w, 44),
                        Symbol::Arrow,
                        step_kind(step).label(),
                    );
                }
                if self.mode == Mode::Edit {
                    view.action(
                        5005,
                        B::new(r.x + 52, self.layout.previous.y, 44, 44),
                        Symbol::Plus,
                        Tone::Accent,
                        "Ajouter une étape",
                    );
                    if self.selected.is_some()
                        && self
                            .workspace
                            .project()
                            .controllers
                            .iter()
                            .any(|c| c.id == draft.id)
                    {
                        view.action(
                            5013,
                            B::new(r.x + 104, self.layout.previous.y, 44, 44),
                            Symbol::Check,
                            Tone::Accent,
                            "Lier ce contrôleur à l’élément sélectionné",
                        );
                    }
                }
                if !self.logic.path.is_empty() {
                    view.action(
                        5009,
                        B::new(r.x + 156, self.layout.previous.y, 44, 44),
                        Symbol::Back,
                        Tone::Quiet,
                        "Revenir à la branche parente",
                    );
                }
            }
        } else {
            let controllers = &self.workspace.project().controllers;
            total = controllers.len();
            if total == 0 {
                view.text(
                    B::new(r.x, y, r.w, 60),
                    "Aucun contrôleur. Ajoutez des étapes typées.",
                    T::Muted,
                );
            }
            for (index, controller) in controllers
                .iter()
                .skip(offset)
                .take(self.logic_rows())
                .enumerate()
            {
                view.row(
                    5050 + index as u16,
                    B::new(r.x, y + index as u16 * 60, r.w, 44),
                    Symbol::Arrow,
                    controller.name.as_str(),
                );
            }
        }
        if offset > 0 {
            view.action(
                30,
                self.layout.previous.bounds(),
                Symbol::Back,
                Tone::Quiet,
                "Étapes ou champs précédents",
            );
        }
        if offset + self.logic_rows() < total {
            view.action(
                31,
                self.layout.next.bounds(),
                Symbol::Arrow,
                Tone::Quiet,
                "Étapes ou champs suivants",
            );
        }
        Ok(())
    }
    fn logic_value(&self, step: &Step, field: Field, label: &mut labels::Label) -> Result<bool> {
        let p = self.workspace.project();
        match (step, field) {
            (Step::Set { memory, .. }, Field::Target) => {
                label.format(format_args!(
                    "{}",
                    p.memories
                        .iter()
                        .find(|m| m.id == *memory)
                        .ok_or(Error::Missing(*memory))?
                        .name
                        .as_str()
                ));
                Ok(false)
            }
            (Step::Request(id), Field::Target) => {
                label.format(format_args!("Requête {}", id.0));
                Ok(false)
            }
            (Step::Call(id), Field::Target) => {
                label.format(format_args!(
                    "{}",
                    p.controllers
                        .iter()
                        .find(|c| c.id == *id)
                        .ok_or(Error::Missing(*id))?
                        .name
                        .as_str()
                ));
                Ok(false)
            }
            (Step::Navigate(id), Field::Target) => {
                label.format(format_args!(
                    "{}",
                    p.pages
                        .iter()
                        .find(|page| page.id == *id)
                        .ok_or(Error::Missing(*id))?
                        .title
                        .as_str()
                ));
                Ok(false)
            }
            (Step::Notify { title, .. }, Field::Title) => {
                label.format(format_args!("{}", title.as_str()));
                Ok(true)
            }
            (Step::Delay(ms), Field::Delay) => {
                label.format(format_args!("{ms}"));
                Ok(true)
            }
            (
                Step::Set { value, .. }
                | Step::Notify { body: value, .. }
                | Step::Condition { value, .. },
                Field::ValueMode,
            ) => {
                label.format(format_args!("{}", data::binding_mode(value)));
                Ok(false)
            }
            (
                Step::Set { value, .. }
                | Step::Notify { body: value, .. }
                | Step::Condition { value, .. },
                Field::Value,
            ) => {
                match value {
                    Binding::Constant(value) => data::format_value(value, label),
                    Binding::Source { memory, .. } => {
                        label.format(format_args!("Mémoire {}", memory.0))
                    }
                    Binding::Formula(formula) => label.format(format_args!("{formula}")),
                }
                Ok(!matches!(value, Binding::Source { .. }))
            }
            _ => Err(Error::Invalid),
        }
    }
}
