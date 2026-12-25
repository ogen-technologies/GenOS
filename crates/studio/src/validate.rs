use crate::{expression::Expression, *};
use alloc::vec::Vec;

pub fn binding(binding: &Binding, project: &Project) -> Result<()> {
    match binding {
        Binding::Constant(v) => v.validate(),
        Binding::Source { memory, path } => {
            if path.len() > DEPTH_LIMIT || path.iter().any(|p| p.is_empty() || p.len() > 96) {
                return Err(Error::Capacity);
            }
            if !project.memories.iter().any(|m| m.id == *memory) {
                return Err(Error::Missing(*memory));
            }
            Ok(())
        }
        Binding::Formula(source) => {
            let expression = Expression::compile(source)?;
            for id in expression.dependencies() {
                if !project.memories.iter().any(|m| m.id == *id) {
                    return Err(Error::Missing(*id));
                }
            }
            Ok(())
        }
    }
}
pub fn project(p: &Project) -> Result<()> {
    if p.id == [0; 32]
        || p.revision == 0
        || p.version == 0
        || p.name.is_empty()
        || p.providers.is_empty()
        || p.pages.is_empty()
    {
        return Err(Error::Invalid);
    }
    let bundle = p.bundle.as_str().as_bytes();
    if bundle.len() < 3
        || !bundle.contains(&b'.')
        || bundle.starts_with(b"os.")
        || bundle.first() == Some(&b'.')
        || bundle.last() == Some(&b'.')
        || bundle.windows(2).any(|w| w == b"..")
        || bundle
            .iter()
            .any(|b| !b.is_ascii_lowercase() && !b.is_ascii_digit() && !matches!(b, b'.' | b'-'))
    {
        return Err(Error::Invalid);
    }
    for (len, limit) in [
        (p.nodes.len(), NODE_LIMIT),
        (p.pages.len(), PAGE_LIMIT),
        (p.providers.len(), PROVIDER_LIMIT),
        (p.connections.len(), CONNECTION_LIMIT),
        (p.requests.len(), REQUEST_LIMIT),
        (p.memories.len(), MEMORY_LIMIT),
        (p.controllers.len(), CONTROLLER_LIMIT),
    ] {
        if len > limit {
            return Err(Error::Capacity);
        }
    }
    let mut ids = Vec::new();
    for id in p
        .pages
        .iter()
        .map(|v| v.id)
        .chain(p.nodes.iter().map(|v| v.id))
        .chain(p.providers.iter().map(|v| v.id))
        .chain(p.connections.iter().map(|v| v.id))
        .chain(p.requests.iter().map(|v| v.id))
        .chain(p.memories.iter().map(|v| v.id))
        .chain(p.controllers.iter().map(|v| v.id))
    {
        id.validate()?;
        if id.0 > p.serial {
            return Err(Error::Invalid);
        }
        if ids.contains(&id) {
            return Err(Error::Duplicate(id));
        }
        ids.push(id);
    }
    if !p.pages.iter().any(|v| v.id == p.entry) {
        return Err(Error::Missing(p.entry));
    }
    for page in &p.pages {
        if page.title.is_empty() || p.pages.iter().filter(|v| v.root == page.root).count() != 1 {
            return Err(Error::Invalid);
        }
        let root = p
            .nodes
            .iter()
            .find(|n| n.id == page.root)
            .ok_or(Error::Missing(page.root))?;
        if root.parent.is_some()
            || root.placement != Placement::Root
            || !matches!(root.component, Component::Container(_))
        {
            return Err(Error::Invalid);
        }
    }
    for node in &p.nodes {
        let mut current = node;
        let mut depth = 0;
        while let Some(parent) = current.parent {
            depth += 1;
            if depth > DEPTH_LIMIT {
                return Err(Error::Cycle(node.id));
            }
            let parent = p
                .nodes
                .iter()
                .find(|n| n.id == parent)
                .ok_or(Error::Missing(parent))?;
            if current.id == parent.id {
                return Err(Error::Cycle(current.id));
            }
            match (parent.component, current.placement) {
                (
                    Component::Container(Layout::Flow { axis, gap, padding }),
                    Placement::Flow { weight, minimum },
                ) if (weight != 0 || minimum[usize::from(axis == Axis::Column)] != 0)
                    && gap <= 256
                    && padding <= 256
                    && minimum.iter().all(|v| *v <= 1600) => {}
                (
                    Component::Container(Layout::Canvas),
                    Placement::Absolute {
                        width,
                        height,
                        x,
                        y,
                        ..
                    },
                ) if width != 0
                    && height != 0
                    && x.checked_add(width).is_some()
                    && y.checked_add(height).is_some() => {}
                _ => return Err(Error::Invalid),
            }
            current = parent;
        }
        if !p.pages.iter().any(|page| page.root == current.id) {
            return Err(Error::Missing(current.id));
        }
        if let Component::Container(Layout::Flow { gap, padding, .. }) = node.component
            && (gap > 256 || padding > 256)
        {
            return Err(Error::Invalid);
        }
        if node.properties.len() > 6 {
            return Err(Error::Capacity);
        }
        for (i, (key, value)) in node.properties.iter().enumerate() {
            if node.properties[..i].iter().any(|(k, _)| k == key) {
                return Err(Error::Invalid);
            }
            binding(value, p)?;
        }
        if let Some(id) = node.action
            && !p.controllers.iter().any(|c| c.id == id)
        {
            return Err(Error::Missing(id));
        }
    }
    for memory in &p.memories {
        if !p.providers.iter().any(|v| v.id == memory.provider) {
            return Err(Error::Missing(memory.provider));
        }
        memory.initial.validate()?;
        if !memory.kind.accepts(&memory.initial) {
            return Err(Error::Type);
        }
    }
    for connection in &p.connections {
        if !p.providers.iter().any(|v| v.id == connection.provider) {
            return Err(Error::Missing(connection.provider));
        }
        let host = connection.host.as_str();
        if connection.port == 0
            || host.is_empty()
            || host.len() > 253
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
            || (!connection.tls && !connection.allow_cleartext)
            || (connection.transport == Transport::ModbusTcp && connection.tls)
        {
            return Err(Error::Invalid);
        }
        if matches!(
            connection.authentication,
            Authentication::Bearer(0)
                | Authentication::Basic(0)
                | Authentication::ClientCertificate(0)
        ) || (!connection.tls && connection.authentication != Authentication::None)
        {
            return Err(Error::Denied);
        }
    }
    for request in &p.requests {
        let connection = p
            .connections
            .iter()
            .find(|v| v.id == request.connection)
            .ok_or(Error::Missing(request.connection))?;
        if !(1..=60_000).contains(&request.timeout_ms) {
            return Err(Error::Invalid);
        }
        let compatible = matches!(
            (connection.transport, &request.kind),
            (Transport::Http, RequestKind::Http { .. })
                | (Transport::WebSocket, RequestKind::WebSocket { .. })
                | (
                    Transport::Mqtt311 | Transport::Mqtt5,
                    RequestKind::Mqtt { .. }
                )
                | (Transport::Tcp, RequestKind::Tcp { .. })
                | (Transport::ModbusTcp, RequestKind::Modbus { .. })
        );
        if !compatible {
            return Err(Error::Type);
        }
        match &request.kind {
            RequestKind::Http { path, .. } | RequestKind::WebSocket { path, .. }
                if !path.as_str().starts_with('/')
                    || path.as_str().starts_with("//")
                    || path.as_str().contains('#') =>
            {
                return Err(Error::Invalid);
            }
            RequestKind::Mqtt {
                topic,
                qos,
                subscribe,
                ..
            } if *qos > 2
                || topic.is_empty()
                || (!subscribe && topic.as_str().bytes().any(|b| matches!(b, b'#' | b'+'))) =>
            {
                return Err(Error::Invalid);
            }
            RequestKind::Modbus {
                unit,
                function,
                address,
                count,
            } => {
                let limit = match function {
                    1 | 2 => 2000,
                    15 => 1968,
                    3 | 4 => 125,
                    5 | 6 => 1,
                    16 => 123,
                    _ => return Err(Error::Unsupported),
                };
                if *unit == 0
                    || *unit > 247
                    || *count == 0
                    || *count > limit
                    || u32::from(*address) + u32::from(*count) > 65536
                {
                    return Err(Error::Invalid);
                }
            }
            RequestKind::Tcp {
                framing:
                    Framing::Fixed(0)
                    | Framing::LengthPrefixed {
                        bytes: 0 | 3 | 5..=255,
                        ..
                    },
            } => return Err(Error::Invalid),
            _ => {}
        }
        if let Some(id) = request.output
            && !p.memories.iter().any(|m| m.id == id)
        {
            return Err(Error::Missing(id));
        }
        binding(&request.input, p)?;
    }
    fn steps(
        p: &Project,
        values: &[Step],
        depth: usize,
        count: &mut usize,
        calls: &mut Vec<Id>,
    ) -> Result<()> {
        if depth > DEPTH_LIMIT {
            return Err(Error::Capacity);
        }
        for s in values {
            *count = count.checked_add(1).ok_or(Error::Capacity)?;
            if *count > STEP_LIMIT {
                return Err(Error::Capacity);
            }
            match s {
                Step::Set { memory, value } => {
                    let target = p
                        .memories
                        .iter()
                        .find(|v| v.id == *memory)
                        .ok_or(Error::Missing(*memory))?;
                    binding(value, p)?;
                    if let Binding::Constant(value) = value
                        && !target.kind.accepts(value)
                    {
                        return Err(Error::Type);
                    }
                }
                Step::Request(id) => {
                    if !p.requests.iter().any(|v| v.id == *id) {
                        return Err(Error::Missing(*id));
                    }
                }
                Step::Navigate(id) => {
                    if !p.pages.iter().any(|v| v.id == *id) {
                        return Err(Error::Missing(*id));
                    }
                }
                Step::Call(id) => {
                    if !p.controllers.iter().any(|v| v.id == *id) {
                        return Err(Error::Missing(*id));
                    }
                    if calls.contains(id) {
                        return Err(Error::Cycle(*id));
                    }
                    calls.push(*id);
                    let c = p
                        .controllers
                        .iter()
                        .find(|v| v.id == *id)
                        .ok_or(Error::Missing(*id))?;
                    steps(p, &c.steps, depth + 1, count, calls)?;
                    calls.pop();
                }
                Step::Notify { title, body } => {
                    if title.is_empty() {
                        return Err(Error::Invalid);
                    }
                    binding(body, p)?;
                }
                Step::Delay(ms) if *ms == 0 || *ms > 60_000 => return Err(Error::Invalid),
                Step::Condition {
                    value,
                    when_true,
                    when_false,
                } => {
                    binding(value, p)?;
                    steps(p, when_true, depth + 1, count, calls)?;
                    steps(p, when_false, depth + 1, count, calls)?;
                }
                Step::Parallel(v) => {
                    if v.is_empty()
                        || v.len() > 4
                        || v.iter()
                            .any(|s| !matches!(s, Step::Request(_) | Step::Notify { .. }))
                    {
                        return Err(Error::Invalid);
                    }
                    let mut used = Vec::new();
                    for s in v {
                        if let Step::Request(id) = s {
                            if used.contains(id) {
                                return Err(Error::Duplicate(*id));
                            }
                            used.push(*id);
                        }
                    }
                    steps(p, v, depth + 1, count, calls)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
    for controller in &p.controllers {
        if !p.providers.iter().any(|v| v.id == controller.provider) {
            return Err(Error::Missing(controller.provider));
        }
        let mut calls = alloc::vec![controller.id];
        steps(p, &controller.steps, 0, &mut 0, &mut calls)?;
    }
    Ok(())
}
