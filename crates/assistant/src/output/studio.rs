//! Industrial project edits are data, decoded into the same Studio commands as
//! manual editing. No network credential, compiler path or executable is parsed.
use super::{List, RawValue, WireCommand, decode};
use crate::{Error, Result, Words};
use alloc::{string::ToString, vec, vec::Vec};
use core::fmt;
use gen_studio::{self as s, Binding, Command, Id, Value};
use serde::{
    Deserialize,
    de::{self, MapAccess, SeqAccess, Visitor},
};

#[derive(Deserialize)]
struct Tag {
    op: Words<24>,
}
pub(super) fn command(raw: &RawValue) -> Result<Command> {
    // Peek only selects a schema. The selected decoder below always rejects
    // unknown/duplicate fields before any command crosses the tool boundary.
    let tag: Tag = decode(raw)?;
    match tag.op.as_str() {
        "provider" => {
            let v: Provider = decode(raw)?;
            tagged(v.op, "provider")?;
            Ok(Command::SetProvider(s::Provider {
                id: id(v.id)?,
                name: v.name.text(),
            }))
        }
        "connection" => connection(decode(raw)?),
        "request" => request(decode(raw)?),
        "memory" => memory(decode(raw)?),
        "controller" => controller(decode(raw)?),
        "binding" => property(decode(raw)?),
        _ => decode::<WireCommand<'_>>(raw)?.decode(),
    }
}
fn tagged(value: Words<24>, expected: &str) -> Result<()> {
    if value.as_str() == expected {
        Ok(())
    } else {
        Err(Error::Invalid)
    }
}
fn id(value: u32) -> Result<Id> {
    let id = Id(value);
    id.validate().map_err(|_| Error::Invalid)?;
    Ok(id)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Provider {
    op: Words<24>,
    id: u32,
    name: Words<48>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Connection {
    op: Words<24>,
    id: u32,
    provider: u32,
    name: Words<48>,
    transport: Words<16>,
    host: Words<253>,
    port: u16,
    tls: bool,
    allow_cleartext: bool,
    authentication: Words<24>,
    slot: Option<u16>,
}
fn connection(v: Connection) -> Result<Command> {
    tagged(v.op, "connection")?;
    let transport = match v.transport.as_str() {
        "http" => s::Transport::Http,
        "websocket" => s::Transport::WebSocket,
        "mqtt311" => s::Transport::Mqtt311,
        "mqtt5" => s::Transport::Mqtt5,
        "tcp" => s::Transport::Tcp,
        "modbus-tcp" => s::Transport::ModbusTcp,
        _ => return Err(Error::Denied),
    };
    let slot = v.slot.filter(|slot| *slot != 0);
    let authentication = match (v.authentication.as_str(), slot) {
        ("none", None) => s::Authentication::None,
        ("bearer", Some(slot)) => s::Authentication::Bearer(slot),
        ("basic", Some(slot)) => s::Authentication::Basic(slot),
        ("client-certificate", Some(slot)) => s::Authentication::ClientCertificate(slot),
        _ => return Err(Error::Invalid),
    };
    if v.port == 0 || v.host.is_empty() || (!v.tls && !v.allow_cleartext) {
        return Err(Error::Invalid);
    }
    Ok(Command::SetConnection(s::Connection {
        id: id(v.id)?,
        provider: id(v.provider)?,
        name: v.name.text(),
        transport,
        host: v.host.text(),
        port: v.port,
        tls: v.tls,
        allow_cleartext: v.allow_cleartext,
        authentication,
    }))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request<'a> {
    op: Words<24>,
    id: u32,
    connection: u32,
    kind: Words<16>,
    timeout_ms: u32,
    output: Option<u32>,
    method: Option<Words<8>>,
    path: Option<Words<253>>,
    topic: Option<Words<253>>,
    qos: Option<u8>,
    subscribe: Option<bool>,
    retain: Option<bool>,
    unit: Option<u8>,
    function: Option<u8>,
    address: Option<u16>,
    count: Option<u16>,
    framing: Option<Words<16>>,
    delimiter: Option<u8>,
    length: Option<u16>,
    prefix_bytes: Option<u8>,
    little_endian: Option<bool>,
    #[serde(borrow, default, deserialize_with = "super::optional_raw")]
    value: Option<&'a RawValue>,
    source: Option<u32>,
    source_path: Option<Words<96>>,
    formula: Option<Words<192>>,
    millionths: Option<i64>,
}
fn request(v: Request<'_>) -> Result<Command> {
    tagged(v.op, "request")?;
    let count = usize::from(v.method.is_some())
        + usize::from(v.path.is_some())
        + usize::from(v.topic.is_some())
        + usize::from(v.qos.is_some())
        + usize::from(v.subscribe.is_some())
        + usize::from(v.retain.is_some())
        + usize::from(v.unit.is_some())
        + usize::from(v.function.is_some())
        + usize::from(v.address.is_some())
        + usize::from(v.count.is_some())
        + usize::from(v.framing.is_some())
        + usize::from(v.delimiter.is_some())
        + usize::from(v.length.is_some())
        + usize::from(v.prefix_bytes.is_some())
        + usize::from(v.little_endian.is_some());
    let kind = match v.kind.as_str() {
        "http" if count == 2 => s::RequestKind::Http {
            method: match v.method.as_ref().map(Words::as_str) {
                Some("get") => s::Method::Get,
                Some("post") => s::Method::Post,
                Some("put") => s::Method::Put,
                Some("patch") => s::Method::Patch,
                Some("delete") => s::Method::Delete,
                _ => return Err(Error::Invalid),
            },
            path: v.path.as_ref().ok_or(Error::Invalid)?.text(),
        },
        "websocket" if count == 2 => s::RequestKind::WebSocket {
            path: v.path.as_ref().ok_or(Error::Invalid)?.text(),
            subscribe: v.subscribe.ok_or(Error::Invalid)?,
        },
        "mqtt" if count == 4 => s::RequestKind::Mqtt {
            topic: v.topic.as_ref().ok_or(Error::Invalid)?.text(),
            qos: v.qos.ok_or(Error::Invalid)?,
            subscribe: v.subscribe.ok_or(Error::Invalid)?,
            retain: v.retain.ok_or(Error::Invalid)?,
        },
        "modbus" if count == 4 => s::RequestKind::Modbus {
            unit: v.unit.ok_or(Error::Invalid)?,
            function: v.function.ok_or(Error::Invalid)?,
            address: v.address.ok_or(Error::Invalid)?,
            count: v.count.ok_or(Error::Invalid)?,
        },
        "tcp" => {
            let framing = match v.framing.as_ref().map(Words::as_str) {
                Some("delimited") if count == 2 => {
                    s::Framing::Delimited(v.delimiter.ok_or(Error::Invalid)?)
                }
                Some("fixed") if count == 2 => {
                    s::Framing::Fixed(v.length.filter(|v| *v != 0).ok_or(Error::Invalid)?)
                }
                Some("length-prefixed") if count == 3 => s::Framing::LengthPrefixed {
                    bytes: v
                        .prefix_bytes
                        .filter(|v| matches!(v, 1 | 2 | 4))
                        .ok_or(Error::Invalid)?,
                    little_endian: v.little_endian.ok_or(Error::Invalid)?,
                },
                _ => return Err(Error::Invalid),
            };
            s::RequestKind::Tcp { framing }
        }
        _ => return Err(Error::Invalid),
    };
    if v.timeout_ms == 0 || v.timeout_ms > 120_000 {
        return Err(Error::Invalid);
    }
    Ok(Command::SetRequest(s::Request {
        id: id(v.id)?,
        connection: id(v.connection)?,
        kind,
        input: binding(
            v.value,
            v.source,
            v.source_path.as_ref(),
            v.formula.as_ref(),
            v.millionths,
        )?,
        output: v.output.map(id).transpose()?,
        timeout_ms: v.timeout_ms,
    }))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Memory<'a> {
    op: Words<24>,
    id: u32,
    provider: u32,
    name: Words<48>,
    kind: Words<16>,
    persistent: bool,
    #[serde(borrow, default, deserialize_with = "super::optional_raw")]
    initial: Option<&'a RawValue>,
    initial_millionths: Option<i64>,
}
fn memory(v: Memory<'_>) -> Result<Command> {
    tagged(v.op, "memory")?;
    let kind = match v.kind.as_str() {
        "any" => s::ValueType::Any,
        "boolean" => s::ValueType::Boolean,
        "integer" => s::ValueType::Integer,
        "decimal" => s::ValueType::Decimal,
        "text" => s::ValueType::Text,
        "array" => s::ValueType::Array,
        "object" => s::ValueType::Object,
        _ => return Err(Error::Invalid),
    };
    let initial = match (v.initial, v.initial_millionths) {
        (Some(raw), None) => decode::<Input>(raw)?.0,
        (None, Some(value)) => Value::Decimal(value),
        _ => return Err(Error::Invalid),
    };
    if !kind.accepts(&initial) {
        return Err(Error::Invalid);
    }
    Ok(Command::SetMemory(s::Memory {
        id: id(v.id)?,
        provider: id(v.provider)?,
        name: v.name.text(),
        kind,
        initial,
        persistent: v.persistent,
    }))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Property<'a> {
    op: Words<24>,
    node: u32,
    property: Words<16>,
    #[serde(borrow, default, deserialize_with = "super::optional_raw")]
    value: Option<&'a RawValue>,
    source: Option<u32>,
    source_path: Option<Words<96>>,
    formula: Option<Words<192>>,
    millionths: Option<i64>,
}
fn property(v: Property<'_>) -> Result<Command> {
    tagged(v.op, "binding")?;
    let property = match v.property.as_str() {
        "content" => s::Property::Content,
        "value" => s::Property::Value,
        "visible" => s::Property::Visible,
        "enabled" => s::Property::Enabled,
        "minimum" => s::Property::Minimum,
        "maximum" => s::Property::Maximum,
        _ => return Err(Error::Invalid),
    };
    Ok(Command::SetProperty {
        node: id(v.node)?,
        property,
        value: binding(
            v.value,
            v.source,
            v.source_path.as_ref(),
            v.formula.as_ref(),
            v.millionths,
        )?,
    })
}
fn binding(
    value: Option<&RawValue>,
    source: Option<u32>,
    source_path: Option<&Words<96>>,
    formula: Option<&Words<192>>,
    millionths: Option<i64>,
) -> Result<Binding> {
    if source_path.is_some() && source.is_none() {
        return Err(Error::Invalid);
    }
    if usize::from(value.is_some())
        + usize::from(source.is_some())
        + usize::from(formula.is_some())
        + usize::from(millionths.is_some())
        > 1
    {
        return Err(Error::Invalid);
    }
    if let Some(value) = value {
        return Ok(Binding::Constant(decode::<Input>(value)?.0));
    }
    if let Some(value) = millionths {
        return Ok(Binding::Constant(Value::Decimal(value)));
    }
    if let Some(memory) = source {
        return Ok(Binding::Source {
            memory: id(memory)?,
            path: if let Some(path) = source_path {
                let mut parts = Vec::new();
                for part in path.as_str().split('.') {
                    if part.is_empty() || part.len() > 48 || parts.len() == 8 {
                        return Err(Error::Invalid);
                    }
                    parts.push(part.to_string());
                }
                parts
            } else {
                Vec::new()
            },
        });
    }
    if let Some(formula) = formula {
        s::expression::Expression::compile(formula.as_str()).map_err(|_| Error::Invalid)?;
        return Ok(Binding::Formula(formula.as_str().to_string()));
    }
    Ok(Binding::Constant(Value::Null))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Controller<'a> {
    op: Words<24>,
    id: u32,
    provider: u32,
    name: Words<48>,
    #[serde(borrow)]
    steps: List<WireStep<'a>, 16>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireStep<'a> {
    op: Words<16>,
    memory: Option<u32>,
    request: Option<u32>,
    controller: Option<u32>,
    page: Option<u32>,
    ms: Option<u32>,
    title: Option<Words<48>>,
    #[serde(borrow, default, deserialize_with = "super::optional_raw")]
    value: Option<&'a RawValue>,
    source: Option<u32>,
    source_path: Option<Words<96>>,
    formula: Option<Words<192>>,
    millionths: Option<i64>,
    when_true: Option<u32>,
    when_false: Option<u32>,
    first: Option<u32>,
    second: Option<u32>,
}
fn controller(v: Controller<'_>) -> Result<Command> {
    tagged(v.op, "controller")?;
    if v.steps.0.is_empty() {
        return Err(Error::Invalid);
    }
    let mut steps = Vec::with_capacity(v.steps.0.len());
    for step in v.steps.0 {
        steps.push(step.decode()?);
    }
    Ok(Command::SetController(s::Controller {
        id: id(v.id)?,
        provider: id(v.provider)?,
        name: v.name.text(),
        steps,
    }))
}
impl WireStep<'_> {
    fn decode(self) -> Result<s::Step> {
        let path_fields = usize::from(self.source_path.is_some());
        let fields = usize::from(self.memory.is_some())
            + usize::from(self.request.is_some())
            + usize::from(self.controller.is_some())
            + usize::from(self.page.is_some())
            + usize::from(self.ms.is_some())
            + usize::from(self.title.is_some())
            + usize::from(self.value.is_some())
            + usize::from(self.source.is_some())
            + usize::from(self.source_path.is_some())
            + usize::from(self.formula.is_some())
            + usize::from(self.millionths.is_some())
            + usize::from(self.when_true.is_some())
            + usize::from(self.when_false.is_some())
            + usize::from(self.first.is_some())
            + usize::from(self.second.is_some());
        let bcount = usize::from(self.value.is_some())
            + usize::from(self.source.is_some())
            + usize::from(self.formula.is_some())
            + usize::from(self.millionths.is_some());
        Ok(match self.op.as_str() {
            "set" if fields == 2 + path_fields && bcount == 1 => s::Step::Set {
                memory: id(self.memory.ok_or(Error::Invalid)?)?,
                value: binding(
                    self.value,
                    self.source,
                    self.source_path.as_ref(),
                    self.formula.as_ref(),
                    self.millionths,
                )?,
            },
            "request" if fields == 1 => {
                s::Step::Request(id(self.request.ok_or(Error::Invalid)?)?)
            }
            "call" if fields == 1 => s::Step::Call(id(self.controller.ok_or(Error::Invalid)?)?),
            "navigate" if fields == 1 => s::Step::Navigate(id(self.page.ok_or(Error::Invalid)?)?),
            "delay" if fields == 1 => {
                s::Step::Delay(self.ms.filter(|v| *v <= 120_000).ok_or(Error::Invalid)?)
            }
            "notify" if fields == 2 + path_fields && bcount == 1 => s::Step::Notify {
                title: self.title.as_ref().ok_or(Error::Invalid)?.text(),
                body: binding(
                    self.value,
                    self.source,
                    self.source_path.as_ref(),
                    self.formula.as_ref(),
                    self.millionths,
                )?,
            },
            "if" if fields == 3 + path_fields && bcount == 1 => s::Step::Condition {
                value: binding(
                    self.value,
                    self.source,
                    self.source_path.as_ref(),
                    self.formula.as_ref(),
                    self.millionths,
                )?,
                when_true: vec![s::Step::Call(id(self.when_true.ok_or(Error::Invalid)?)?)],
                when_false: vec![s::Step::Call(id(self.when_false.ok_or(Error::Invalid)?)?)],
            },
            "parallel" if fields == 2 => {
                let (a, b) = (
                    id(self.first.ok_or(Error::Invalid)?)?,
                    id(self.second.ok_or(Error::Invalid)?)?,
                );
                if a == b {
                    return Err(Error::Invalid);
                }
                s::Step::Parallel(vec![s::Step::Call(a), s::Step::Call(b)])
            }
            _ => return Err(Error::Invalid),
        })
    }
}

/// Recursive JSON values remain data. Containers are individually capped at16;
/// the outer lexical preflight also bounds total depth/items/bytes before this
/// visitor allocates. Decimal values use explicit integer millionths above.
struct Input(Value);
impl<'de> Deserialize<'de> for Input {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> core::result::Result<Self, D::Error> {
        struct Data;
        impl<'de> Visitor<'de> for Data {
            type Value = Input;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                write!(f, "bounded project data")
            }
            fn visit_unit<E: de::Error>(self) -> core::result::Result<Input, E> {
                Ok(Input(Value::Null))
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> core::result::Result<Input, E> {
                Ok(Input(Value::Boolean(v)))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> core::result::Result<Input, E> {
                Ok(Input(Value::Integer(v)))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> core::result::Result<Input, E> {
                i64::try_from(v)
                    .map(|v| Input(Value::Integer(v)))
                    .map_err(|_| E::custom("integer overflow"))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> core::result::Result<Input, E> {
                let text = Words::<384>::new(v).map_err(|_| E::custom("bounded data string"))?;
                Ok(Input(Value::Text(text.as_str().to_string())))
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut a: A,
            ) -> core::result::Result<Input, A::Error> {
                let mut values = Vec::new();
                while let Some(Input(v)) = a.next_element()? {
                    if values.len() == 16 {
                        return Err(de::Error::custom("data capacity"));
                    }
                    values.push(v);
                }
                Ok(Input(Value::Array(values)))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut a: A,
            ) -> core::result::Result<Input, A::Error> {
                let mut object = Value::Object(Vec::new());
                let Value::Object(values) = &mut object else {
                    unreachable!()
                };
                while let Some(key) = a.next_key::<Words<48>>()? {
                    if values.len() == 16
                        || key.is_empty()
                        || values.iter().any(|(k, _)| k == key.as_str())
                    {
                        return Err(de::Error::custom("data keys"));
                    }
                    let Input(v) = a.next_value()?;
                    values.push((key.as_str().to_string(), v));
                }
                Ok(Input(object))
            }
        }
        d.deserialize_any(Data)
    }
}
