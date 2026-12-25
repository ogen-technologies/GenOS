//! Shared manual/assistant defaults. This plans commands; the validated,
//! revision-checked Workspace is the only commit boundary.
use crate::*;
use alloc::{vec, vec::Vec};
use gen_app_contract::Text;
pub const fn default_flow(component: &Component) -> Placement {
    if matches!(component, Component::Container(_)) {
        Placement::Flow {
            weight: 1,
            minimum: [96, 120],
        }
    } else {
        Placement::Flow {
            weight: 0,
            minimum: [48, 48],
        }
    }
}
/// IDs come only from this exact source. Input/toggle memory is part of the same
/// transaction, so neither UI nor assistant can create a half-bound control.
pub fn insert(
    project: &Project,
    parent: Id,
    component: Component,
    placement: Placement,
    label: Text<96>,
) -> Result<Vec<Command>> {
    if project.nodes.len() >= NODE_LIMIT {
        return Err(Error::Capacity);
    }
    if !project
        .nodes
        .iter()
        .any(|node| node.id == parent && matches!(node.component, Component::Container(_)))
    {
        return Err(Error::Missing(parent));
    }
    let id = project.next_id()?;
    let mut node = Node {
        id,
        parent: Some(parent),
        placement,
        component,
        label,
        properties: if matches!(component, Component::Text | Component::Button) {
            vec![(
                Property::Content,
                Binding::Constant(Value::Text(label.as_str().into())),
            )]
        } else {
            Vec::new()
        },
        action: None,
    };
    let mut commands = Vec::new();
    commands.try_reserve_exact(2).map_err(|_| Error::Capacity)?;
    if matches!(component, Component::Input | Component::Toggle) {
        if project.memories.len() >= MEMORY_LIMIT {
            return Err(Error::Capacity);
        }
        let memory = Id(id.0.checked_add(1).ok_or(Error::Capacity)?);
        node.properties.push((
            Property::Value,
            Binding::Source {
                memory,
                path: Vec::new(),
            },
        ));
        let mut end = label.as_str().len().min(48);
        while !label.as_str().is_char_boundary(end) {
            end -= 1;
        }
        let name = if end == 0 {
            Text::literal("Valeur")
        } else {
            Text::new(&label.as_str()[..end]).map_err(|_| Error::Invalid)?
        };
        commands.push(Command::Insert(node));
        commands.push(Command::SetMemory(Memory {
            id: memory,
            provider: project.providers.first().ok_or(Error::Invalid)?.id,
            name,
            kind: if component == Component::Toggle {
                ValueType::Boolean
            } else {
                ValueType::Text
            },
            initial: if component == Component::Toggle {
                Value::Boolean(false)
            } else {
                Value::Text(alloc::string::String::new())
            },
            persistent: false,
        }));
    } else {
        commands.push(Command::Insert(node));
    }
    Ok(commands)
}
