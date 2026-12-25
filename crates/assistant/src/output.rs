//! Strict bounded schema, not Markdown extraction or free-form tool execution.
use crate::{
    Error, Result, Role, Scope, TaskId, Words,
    tools::{Call, Control, Screen, Tool, Topic},
};
use alloc::{boxed::Box, string::ToString, vec::Vec};
use core::{fmt, marker::PhantomData};
use gen_app_contract::{AppId, Text, actions, authoring::ports};
use gen_studio::{Binding, Command, Component, Id, Node, Placement, Property, Value};
use serde::{
    Deserialize,
    de::{self, SeqAccess, Visitor},
};
use serde_json::value::RawValue;
mod studio;

pub struct TaskSpec {
    pub id: TaskId,
    pub role: Role,
    pub goal: Words<512>,
    pub after: Vec<TaskId>,
    pub purpose: Option<crate::Purpose>,
}
pub enum Response {
    Done(Box<Words<512>>),
    Delegate(Vec<TaskSpec>),
    Tools(Vec<Call>),
}

impl<'de, const N: usize> Deserialize<'de> for Words<N> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> core::result::Result<Self, D::Error> {
        struct TextVisitor<const N: usize>;
        impl<'de, const N: usize> Visitor<'de> for TextVisitor<N> {
            type Value = Words<N>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                write!(f, "a bounded UTF-8 string")
            }
            fn visit_str<E: de::Error>(self, value: &str) -> core::result::Result<Self::Value, E> {
                Words::new(value).map_err(|_| E::custom("invalid bounded text"))
            }
        }
        deserializer.deserialize_str(TextVisitor::<N>)
    }
}
struct List<T, const N: usize>(Vec<T>);
impl<'de, T: Deserialize<'de>, const N: usize> Deserialize<'de> for List<T, N> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> core::result::Result<Self, D::Error> {
        struct Bounded<T, const N: usize>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>, const N: usize> Visitor<'de> for Bounded<T, N> {
            type Value = List<T, N>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                write!(f, "a bounded sequence")
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> core::result::Result<Self::Value, A::Error> {
                if sequence.size_hint().is_some_and(|n| n > N) {
                    return Err(de::Error::custom("sequence capacity"));
                }
                let mut values = Vec::with_capacity(N);
                while let Some(value) = sequence.next_element()? {
                    if values.len() == N {
                        return Err(de::Error::custom("sequence capacity"));
                    }
                    values.push(value);
                }
                Ok(List(values))
            }
        }
        d.deserialize_seq(Bounded::<T, N>(PhantomData))
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireResponse<'a> {
    schema: u8,
    kind: Words<16>,
    message: Option<Words<512>>,
    tasks: Option<List<WireTask, 16>>,
    #[serde(borrow)]
    calls: Option<List<WireCall<'a>, 8>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireTask {
    id: u8,
    role: Words<16>,
    goal: Words<512>,
    after: List<u8, 16>,
    purpose: Option<Words<8>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireCall<'a> {
    tool: Words<32>,
    intention: Words<96>,
    #[serde(borrow)]
    args: &'a RawValue,
}
/// Lexical bounds are checked before serde allocates an escaped-string scratch
/// or visits a container. The subsequent typed decoder rejects duplicate keys.
pub fn parse(bytes: &[u8], scope: Scope) -> Result<Response> {
    preflight(bytes)?;
    scope.validate()?;
    let wire: WireResponse<'_> = serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
    if wire.schema != 1 {
        return Err(Error::Invalid);
    }
    match (wire.kind.as_str(), wire.message, wire.tasks, wire.calls) {
        ("done", Some(message), None, None) if !message.is_empty() => {
            Ok(Response::Done(Box::new(message)))
        }
        ("delegate", None, Some(List(tasks)), None) if !tasks.is_empty() => {
            let mut result = Vec::with_capacity(tasks.len());
            for task in tasks {
                if task.goal.is_empty() {
                    return Err(Error::Invalid);
                }
                let role = match task.role.as_str() {
                    "router" => Role::Router,
                    "os" => Role::Os,
                    "studio" => Role::Studio,
                    "reviewer" => Role::Reviewer,
                    _ => return Err(Error::Denied),
                };
                let mut after = Vec::with_capacity(task.after.0.len());
                for value in task.after.0 {
                    let id = TaskId::new(value)?;
                    if after.contains(&id) {
                        return Err(Error::Invalid);
                    }
                    after.push(id);
                }
                result.push(TaskSpec {
                    id: TaskId::new(task.id)?,
                    role,
                    goal: task.goal,
                    after,
                    purpose: match task.purpose.as_ref().map(Words::as_str) {
                        None => None,
                        Some("question") => Some(crate::Purpose::Question),
                        Some("change") => Some(crate::Purpose::Change),
                        _ => return Err(Error::Invalid),
                    },
                });
            }
            Ok(Response::Delegate(result))
        }
        ("tools", None, None, Some(List(calls))) if !calls.is_empty() => {
            let mut result = Vec::with_capacity(calls.len());
            for call in calls {
                if call.intention.is_empty() {
                    return Err(Error::Invalid);
                }
                let tool = tool(call.tool.as_str(), call.args, scope)?;
                tool.validate_scope(scope)?;
                result.push(Call {
                    tool,
                    intention: call.intention,
                });
            }
            Ok(Response::Tools(result))
        }
        _ => Err(Error::Invalid),
    }
}
fn preflight(bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() || bytes.len() > crate::OUTPUT_BYTES {
        return Err(Error::Capacity);
    }
    let (mut quoted, mut escaped, mut depth, mut containers, mut separators) =
        (false, false, 0usize, 0usize, 0usize);
    for &byte in bytes {
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
        } else {
            match byte {
                b'"' => quoted = true,
                b'{' | b'[' => {
                    depth += 1;
                    containers += 1;
                    if depth > 8 || containers > 128 {
                        return Err(Error::Capacity);
                    }
                }
                b'}' | b']' => {
                    depth = depth.checked_sub(1).ok_or(Error::Invalid)?;
                }
                b',' | b':' => {
                    separators += 1;
                    if separators > 512 {
                        return Err(Error::Capacity);
                    }
                }
                _ => {}
            }
        }
    }
    if quoted || escaped || depth != 0 {
        return Err(Error::Invalid);
    }
    Ok(())
}
fn optional_raw<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> core::result::Result<Option<&'de RawValue>, D::Error> {
    <&'de RawValue>::deserialize(d).map(Some)
}
fn decode<'a, T: Deserialize<'a>>(raw: &'a RawValue) -> Result<T> {
    serde_json::from_str(raw.get()).map_err(|_| Error::Invalid)
}
fn project(scope: Scope) -> Result<ports::ProjectRevision> {
    scope.project.ok_or(Error::Denied)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inspect {
    topic: Words<24>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Navigate {
    screen: Words<24>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlArgs {
    control: Words<24>,
    enabled: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    page: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch<'a> {
    #[serde(borrow)]
    commands: List<&'a RawValue, 8>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Invoke<'a> {
    application: Words<64>,
    action: u16,
    #[serde(borrow)]
    arguments: List<&'a RawValue, 3>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Authoring {
    operation: Words<16>,
    architecture: Option<Words<16>>,
    artifact: Option<Words<64>>,
}

fn tool(name: &str, args: &RawValue, scope: Scope) -> Result<Tool> {
    Ok(match name {
        "os.inspect" => {
            let args: Inspect = decode(args)?;
            Tool::OsInspect(match args.topic.as_str() {
                "capabilities" => Topic::Capabilities,
                "controls" => Topic::Controls,
                "applications" => Topic::Applications,
                "current-view" => Topic::CurrentView,
                _ => return Err(Error::Denied),
            })
        }
        "os.navigate" => {
            let args: Navigate = decode(args)?;
            Tool::OsNavigate(match args.screen.as_str() {
                "home" => Screen::Home,
                "applications" => Screen::Applications,
                "supervision" => Screen::Supervision,
                "settings" => Screen::Settings,
                "communication" => Screen::Communication,
                _ => return Err(Error::Denied),
            })
        }
        "os.control" => {
            let args: ControlArgs = decode(args)?;
            Tool::OsControl {
                control: match args.control.as_str() {
                    "energy-saver" => Control::EnergySaver,
                    "wifi" => Control::Wifi,
                    "bluetooth" => Control::Bluetooth,
                    "airplane" => Control::Airplane,
                    _ => return Err(Error::Denied),
                },
                enabled: args.enabled,
            }
        }
        "os.action" => {
            let args: Invoke<'_> = decode(args)?;
            let target = AppId(digest(args.application.as_str())?);
            if target.0 == [0; 32] {
                return Err(Error::Invalid);
            }
            let mut values = [None; 3];
            for (slot, raw) in values.iter_mut().zip(args.arguments.0) {
                *slot = Some(action_value(raw)?);
            }
            Tool::OsAction(actions::Request {
                target,
                invocation: actions::Invocation::new(args.action, values)
                    .map_err(|_| Error::Capacity)?,
            })
        }
        "studio.inspect" => {
            let _: Empty = decode(args)?;
            Tool::StudioInspect(project(scope)?)
        }
        "studio.validate" => {
            let _: Empty = decode(args)?;
            Tool::StudioValidate(project(scope)?)
        }
        "studio.navigate" => {
            let args: Page = decode(args)?;
            let page = Id(args.page);
            page.validate().map_err(|_| Error::Invalid)?;
            Tool::StudioNavigate {
                project: project(scope)?,
                page,
            }
        }
        "studio.patch" => {
            let args: Patch<'_> = decode(args)?;
            if args.commands.0.is_empty() {
                return Err(Error::Invalid);
            }
            let mut commands = Vec::with_capacity(args.commands.0.len());
            for command in args.commands.0 {
                commands.push(studio::command(command)?);
            }
            Tool::StudioPatch {
                project: project(scope)?,
                commands,
            }
        }
        "studio.authoring" => {
            let args: Authoring = decode(args)?;
            let operation = match args.operation.as_str() {
                "validate" => ports::Operation::Validate,
                "build" => {
                    ports::Operation::Build(match args.architecture.as_ref().map(Words::as_str) {
                        Some("aarch64") => gen_app_contract::ExecutableArchitecture::Aarch64,
                        Some("x86_64") => gen_app_contract::ExecutableArchitecture::X86_64,
                        _ => return Err(Error::Invalid),
                    })
                }
                "review" => ports::Operation::Review,
                "submit" => ports::Operation::Submit,
                "reconcile" => ports::Operation::Reconcile,
                _ => return Err(Error::Denied),
            };
            if !matches!(operation, ports::Operation::Build(_)) && args.architecture.is_some() {
                return Err(Error::Invalid);
            }
            Tool::StudioAuthoring(ports::Request {
                project: project(scope)?,
                operation,
                artifact: args
                    .artifact
                    .as_ref()
                    .map(|v| digest(v.as_str()))
                    .transpose()?,
            })
        }
        _ => return Err(Error::Denied),
    })
}
fn digest(value: &str) -> Result<[u8; 32]> {
    if value.len() != 64 {
        return Err(Error::Invalid);
    }
    let mut out = [0; 32];
    fn digit(v: u8) -> Result<u8> {
        match v {
            b'0'..=b'9' => Ok(v - b'0'),
            b'a'..=b'f' => Ok(v - b'a' + 10),
            _ => Err(Error::Invalid),
        }
    }
    for (slot, pair) in out.iter_mut().zip(value.as_bytes().chunks_exact(2)) {
        *slot = digit(pair[0])? * 16 + digit(pair[1])?;
    }
    Ok(out)
}
fn action_value(raw: &RawValue) -> Result<actions::Value> {
    if raw.get().starts_with('"') {
        let v: Words<64> = decode(raw)?;
        Ok(actions::Value::Text(v.text()))
    } else if raw.get() == "true" {
        Ok(actions::Value::Boolean(true))
    } else if raw.get() == "false" {
        Ok(actions::Value::Boolean(false))
    } else {
        Ok(actions::Value::Integer(decode(raw)?))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireCommand<'a> {
    op: Words<24>,
    node: Option<u32>,
    parent: Option<u32>,
    label: Option<Words<96>>,
    name: Option<Words<48>>,
    version: Option<u64>,
    component: Option<Words<16>>,
    property: Option<Words<16>>,
    action: Option<u32>,
    page: Option<u32>,
    root: Option<u32>,
    #[serde(borrow, default, deserialize_with = "optional_raw")]
    value: Option<&'a RawValue>,
}
impl WireCommand<'_> {
    fn fields(&self) -> usize {
        usize::from(self.node.is_some())
            + usize::from(self.parent.is_some())
            + usize::from(self.label.is_some())
            + usize::from(self.name.is_some())
            + usize::from(self.version.is_some())
            + usize::from(self.component.is_some())
            + usize::from(self.property.is_some())
            + usize::from(self.action.is_some())
            + usize::from(self.page.is_some())
            + usize::from(self.root.is_some())
            + usize::from(self.value.is_some())
    }
    fn id(value: Option<u32>) -> Result<Id> {
        let id = Id(value.ok_or(Error::Invalid)?);
        id.validate().map_err(|_| Error::Invalid)?;
        Ok(id)
    }
    fn decode(self) -> Result<Command> {
        let count = self.fields();
        Ok(match self.op.as_str() {
            "rename" if count == 1 => {
                Command::Rename(self.name.as_ref().ok_or(Error::Invalid)?.text())
            }
            "version" if count == 1 => Command::SetVersion(self.version.ok_or(Error::Invalid)?),
            "label" if count == 2 => Command::SetLabel {
                node: Self::id(self.node)?,
                label: self.label.as_ref().ok_or(Error::Invalid)?.text(),
            },
            "remove" if count == 1 => Command::Remove(Self::id(self.node)?),
            "action" if count == 2 && self.action.is_some() => Command::SetAction {
                node: Self::id(self.node)?,
                action: self.action.filter(|v| *v != 0).map(Id),
            },
            "move" if count == 2 => Command::Move {
                node: Self::id(self.node)?,
                parent: Self::id(self.parent)?,
                placement: Placement::Flow {
                    weight: 1,
                    minimum: [0, 0],
                },
                before: None,
            },
            "insert" if count == 4 => {
                let component = match self.component.as_ref().map(Words::as_str) {
                    Some("container") => Component::Container(gen_studio::Layout::Flow {
                        axis: gen_studio::Axis::Column,
                        gap: 12,
                        padding: 12,
                    }),
                    Some("text") => Component::Text,
                    Some("button") => Component::Button,
                    Some("input") => Component::Input,
                    Some("toggle") => Component::Toggle,
                    Some("slider") => Component::Slider,
                    Some("gauge") => Component::Gauge,
                    Some("chart") => Component::Chart,
                    Some("list") => Component::List,
                    Some("table") => Component::Table,
                    _ => return Err(Error::Denied),
                };
                Command::Insert(Node {
                    id: Self::id(self.node)?,
                    parent: Some(Self::id(self.parent)?),
                    placement: gen_studio::factory::default_flow(&component),
                    component,
                    label: self.label.as_ref().ok_or(Error::Invalid)?.text(),
                    properties: Vec::new(),
                    action: None,
                })
            }
            "property" if count == 3 => {
                let property = match self.property.as_ref().map(Words::as_str) {
                    Some("content") => Property::Content,
                    Some("value") => Property::Value,
                    Some("visible") => Property::Visible,
                    Some("enabled") => Property::Enabled,
                    Some("minimum") => Property::Minimum,
                    Some("maximum") => Property::Maximum,
                    _ => return Err(Error::Denied),
                };
                let raw = self.value.ok_or(Error::Invalid)?;
                let value = if raw.get() == "null" {
                    Value::Null
                } else {
                    match action_value(raw)? {
                        actions::Value::Text(t) => Value::Text(t.as_str().to_string()),
                        actions::Value::Integer(v) => Value::Integer(v),
                        actions::Value::Boolean(v) => Value::Boolean(v),
                    }
                };
                Command::SetProperty {
                    node: Self::id(self.node)?,
                    property,
                    value: Binding::Constant(value),
                }
            }
            "page" if count == 3 => {
                let root = Self::id(self.root)?;
                Command::AddPage {
                    page: gen_studio::Page {
                        id: Self::id(self.page)?,
                        title: self.name.as_ref().ok_or(Error::Invalid)?.text(),
                        root,
                    },
                    root: Node {
                        id: root,
                        parent: None,
                        placement: Placement::Root,
                        component: Component::Container(gen_studio::Layout::Flow {
                            axis: gen_studio::Axis::Column,
                            gap: 12,
                            padding: 12,
                        }),
                        label: Text::EMPTY,
                        properties: Vec::new(),
                        action: None,
                    },
                }
            }
            "remove-page" if count == 1 => Command::RemovePage(Self::id(self.page)?),
            _ => return Err(Error::Invalid),
        })
    }
}
