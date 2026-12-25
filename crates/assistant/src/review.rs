//! Canonical, allocation-free review of the actual typed command. Model prose
//! is never the confirmation summary. Overflow refuses confirmation entirely.
use crate::{Words, tools::Tool};
use core::fmt::{self, Write};
use gen_studio::{Binding, Command, RequestKind, Step, Value};
use zeroize::Zeroize;
pub struct Description {
    pub text: Words<512>,
    pub complete: bool,
}
struct Buffer {
    bytes: [u8; 512],
    len: usize,
}
impl Write for Buffer {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        let end = self
            .len
            .checked_add(value.len())
            .filter(|end| *end <= self.bytes.len())
            .ok_or(fmt::Error)?;
        self.bytes[self.len..end].copy_from_slice(value.as_bytes());
        self.len = end;
        Ok(())
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
    }
}
pub fn describe(tool: &Tool) -> Description {
    let mut output = Buffer {
        bytes: [0; 512],
        len: 0,
    };
    let result = tool_description(tool, &mut output);
    if result.is_ok() {
        let text = core::str::from_utf8(&output.bytes[..output.len])
            .ok()
            .and_then(|s| Words::new(s).ok());
        if let Some(text) = text {
            return Description {
                text,
                complete: true,
            };
        }
    }
    Description{text:Words::new("Étape trop volumineuse pour une revue complète. Refusez et demandez une étape plus petite.").expect("fixed review text"),complete:false}
}
fn tool_description(tool: &Tool, out: &mut impl Write) -> fmt::Result {
    match tool {
        Tool::OsInspect(topic) => write!(out, "Lire les métadonnées OS : {topic:?}"),
        Tool::OsNavigate(screen) => write!(out, "Ouvrir la vue {screen:?}"),
        Tool::OsControl { control, enabled } => write!(
            out,
            "Contrôle OS {control:?} = {enabled}. Wi-Fi/Bluetooth/mode avion modifient les autorisations radio ; aucune permission d'application n'est ajoutée."
        ),
        Tool::OsAction(request) => {
            out.write_str("Application ")?;
            for byte in request.target.0 {
                write!(out, "{byte:02x}")?;
            }
            write!(out, " ; action {} ; arguments [", request.invocation.action)?;
            for (i, value) in request.invocation.arguments().enumerate() {
                if i != 0 {
                    out.write_str(", ")?;
                }
                match value {
                    None => out.write_str("absent")?,
                    Some(gen_app_contract::actions::Value::Text(value)) => {
                        write!(out, "{:?}", value.as_str())?
                    }
                    Some(gen_app_contract::actions::Value::Integer(value)) => {
                        write!(out, "{value}")?
                    }
                    Some(gen_app_contract::actions::Value::Boolean(value)) => {
                        write!(out, "{value}")?
                    }
                }
            }
            out.write_str("]")
        }
        Tool::StudioInspect(project)
        | Tool::StudioValidate(project)
        | Tool::StudioNavigate { project, .. }
        | Tool::StudioPatch { project, .. } => {
            out.write_str("Projet ")?;
            for byte in project.project {
                write!(out, "{byte:02x}")?;
            }
            write!(out, " ; révision {} ; ", project.revision)?;
            match tool {
                Tool::StudioInspect(_) => out.write_str("lire le document sélectionné"),
                Tool::StudioValidate(_) => out.write_str("valider le document"),
                Tool::StudioNavigate { page, .. } => write!(out, "ouvrir page {}", page.0),
                Tool::StudioPatch { commands, .. } => {
                    for (i, command) in commands.iter().enumerate() {
                        if i != 0 {
                            out.write_str(" ; ")?;
                        }
                        command_description(command, out)?;
                    }
                    Ok(())
                }
                _ => Err(fmt::Error),
            }
        }
        Tool::StudioAuthoring(request) => {
            out.write_str("Projet ")?;
            for byte in request.project.project {
                write!(out, "{byte:02x}")?;
            }
            write!(
                out,
                " ; révision {} ; {:?}",
                request.project.revision, request.operation
            )
        }
    }
}
fn command_description(command: &Command, out: &mut impl Write) -> fmt::Result {
    match command {
        Command::Rename(value) => write!(out, "Nom={:?}", value.as_str()),
        Command::SetVersion(value) => write!(out, "Version={value}"),
        Command::Insert(node) => node_description(node, out),
        Command::Remove(id) => write!(out, "Supprimer élément {}", id.0),
        Command::Move {
            node,
            parent,
            placement,
            before,
        } => write!(
            out,
            "Déplacer {} vers {} {:?} avant {:?}",
            node.0, parent.0, placement, before
        ),
        Command::SetProperty {
            node,
            property,
            value,
        } => {
            write!(out, "Élément {} {property:?}=", node.0)?;
            binding(value, out)
        }
        Command::SetLabel { node, label } => {
            write!(out, "Élément {} texte={:?}", node.0, label.as_str())
        }
        Command::SetAction { node, action } => write!(out, "Élément {} action={action:?}", node.0),
        Command::AddPage { page, root } => {
            write!(
                out,
                "Page {} {:?} racine {} ; ",
                page.id.0,
                page.title.as_str(),
                page.root.0
            )?;
            node_description(root, out)
        }
        Command::RemovePage(id) => write!(out, "Supprimer page {}", id.0),
        Command::AddProvider(provider) | Command::SetProvider(provider) => write!(
            out,
            "Provider {} {:?}",
            provider.id.0,
            provider.name.as_str()
        ),
        Command::SetConnection(connection) => write!(
            out,
            "Connexion {} provider{} {:?} {:?} {}:{} TLS={} clair={} auth={:?}",
            connection.id.0,
            connection.provider.0,
            connection.name.as_str(),
            connection.transport,
            connection.host.as_str(),
            connection.port,
            connection.tls,
            connection.allow_cleartext,
            connection.authentication
        ),
        Command::SetRequest(request) => {
            write!(
                out,
                "Requête {} connexion{} délai{}ms sortie{:?} ",
                request.id.0, request.connection.0, request.timeout_ms, request.output
            )?;
            match &request.kind {
                RequestKind::Http { method, path } => {
                    write!(out, "HTTP {method:?} {:?}", path.as_str())?
                }
                RequestKind::WebSocket { path, subscribe } => {
                    write!(out, "WS {:?} abonnement={subscribe}", path.as_str())?
                }
                RequestKind::Mqtt {
                    topic,
                    qos,
                    subscribe,
                    retain,
                } => write!(
                    out,
                    "MQTT {:?} QoS{qos} abonnement={subscribe} retenu={retain}",
                    topic.as_str()
                )?,
                RequestKind::Tcp { framing } => write!(out, "TCP {framing:?}")?,
                RequestKind::Modbus {
                    unit,
                    function,
                    address,
                    count,
                } => write!(
                    out,
                    "Modbus unité{unit} fonction{function} adresse{address} nombre{count}"
                )?,
            }
            out.write_str(" entrée=")?;
            binding(&request.input, out)
        }
        Command::SetMemory(memory) => {
            write!(
                out,
                "Mémoire {} provider{} {:?} {:?} durable={} valeur=",
                memory.id.0,
                memory.provider.0,
                memory.name.as_str(),
                memory.kind,
                memory.persistent
            )?;
            value(&memory.initial, out)
        }
        Command::SetController(controller) => {
            write!(
                out,
                "Contrôleur {} provider{} {:?} [",
                controller.id.0,
                controller.provider.0,
                controller.name.as_str()
            )?;
            steps(&controller.steps, out)?;
            out.write_str("]")
        }
    }
}
fn node_description(node: &gen_studio::Node, out: &mut impl Write) -> fmt::Result {
    write!(
        out,
        "Élément {} parent{:?} {:?} {:?} texte={:?} action{:?} propriétés[",
        node.id.0,
        node.parent,
        node.component,
        node.placement,
        node.label.as_str(),
        node.action
    )?;
    for (i, (property, source)) in node.properties.iter().enumerate() {
        if i != 0 {
            out.write_str(", ")?;
        }
        write!(out, "{property:?}=")?;
        binding(source, out)?;
    }
    out.write_str("]")
}
fn binding(source: &Binding, out: &mut impl Write) -> fmt::Result {
    match source {
        Binding::Constant(v) => value(v, out),
        Binding::Source { memory, path } => write!(out, "mémoire{} chemin{path:?}", memory.0),
        Binding::Formula(formula) => write!(out, "formule {formula:?}"),
    }
}
fn value(value: &Value, out: &mut impl Write) -> fmt::Result {
    match value {
        Value::Null => out.write_str("null"),
        Value::Boolean(value) => write!(out, "{value}"),
        Value::Integer(value) => write!(out, "{value}"),
        Value::Decimal(value) => write!(out, "{value}/1000000"),
        Value::Text(value) => write!(out, "{value:?}"),
        Value::Array(values) => {
            out.write_str("[")?;
            for (i, v) in values.iter().enumerate() {
                if i != 0 {
                    out.write_str(",")?;
                }
                self::value(v, out)?;
            }
            out.write_str("]")
        }
        Value::Object(values) => {
            out.write_str("{")?;
            for (i, (key, v)) in values.iter().enumerate() {
                if i != 0 {
                    out.write_str(",")?;
                }
                write!(out, "{key:?}:")?;
                self::value(v, out)?;
            }
            out.write_str("}")
        }
    }
}
fn steps(values: &[Step], out: &mut impl Write) -> fmt::Result {
    for (i, step) in values.iter().enumerate() {
        if i != 0 {
            out.write_str(" ; ")?;
        }
        match step {
            Step::Set { memory, value } => {
                write!(out, "mémoire{}=", memory.0)?;
                binding(value, out)?;
            }
            Step::Request(id) => write!(out, "requête{}", id.0)?,
            Step::Call(id) => write!(out, "contrôleur{}", id.0)?,
            Step::Navigate(id) => write!(out, "page{}", id.0)?,
            Step::Notify { title, body } => {
                write!(out, "notification {:?} ", title.as_str())?;
                binding(body, out)?;
            }
            Step::Delay(ms) => write!(out, "attendre{ms}ms")?,
            Step::Condition {
                value,
                when_true,
                when_false,
            } => {
                out.write_str("si ")?;
                binding(value, out)?;
                out.write_str(" alors[")?;
                steps(when_true, out)?;
                out.write_str("] sinon[")?;
                steps(when_false, out)?;
                out.write_str("]")?;
            }
            Step::Parallel(values) => {
                out.write_str("parallèle[")?;
                steps(values, out)?;
                out.write_str("]")?;
            }
        }
    }
    Ok(())
}
