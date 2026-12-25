//! Typed data authoring. Drafts never execute a request or contain credentials.
use super::*;
mod presentation;
use alloc::string::ToString;
use gen_uix::{Bounds as B, Symbol, TextStyle as T, Tone, View};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Section {
    Providers,
    Connections,
    Requests,
    Memories,
    Bindings,
}
impl Section {
    const ALL: [Self; 5] = [
        Self::Providers,
        Self::Connections,
        Self::Requests,
        Self::Memories,
        Self::Bindings,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Providers => "Sources",
            Self::Connections => "Connexions",
            Self::Requests => "Requêtes",
            Self::Memories => "Mémoires",
            Self::Bindings => "Liaisons de l’élément",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum Field {
    Name,
    Provider,
    Transport,
    Host,
    Port,
    Tls,
    Cleartext,
    Authentication,
    CredentialSlot,
    Connection,
    Method,
    Path,
    Subscribe,
    Qos,
    Retain,
    Framing,
    FrameSize,
    LittleEndian,
    Unit,
    Function,
    Address,
    Count,
    Timeout,
    Output,
    InputMode,
    Input,
    Type,
    Initial,
    Persistent,
    ItemType,
    Item,
    ItemKey,
    Property,
    Memory,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Intent {
    Section(Section),
    New,
    Select(Id),
    Set(Field, Text<96>),
    Cycle(Field),
    Apply,
    Cancel,
    Page(i8),
    AppendValue,
    RemoveValue,
    NextValue(i8),
    ConfigureCredential,
    BindSelected { property: Property, memory: Id },
}
pub enum Draft {
    Provider(Provider),
    Connection(Connection),
    Request(Request),
    Memory(Memory),
}
pub(crate) fn credential_supported(connection: &Connection) -> bool {
    connection.tls
        && !connection.allow_cleartext
        && match connection.authentication {
            Authentication::Bearer(_) => {
                matches!(connection.transport, Transport::Http | Transport::WebSocket)
            }
            Authentication::Basic(_) => matches!(
                connection.transport,
                Transport::Http | Transport::WebSocket | Transport::Mqtt311 | Transport::Mqtt5
            ),
            _ => false,
        }
}
pub(crate) struct State {
    section: Section,
    draft: Option<Draft>,
    revision: u64,
    offset: usize,
    fields: usize,
    item: usize,
    picking: bool,
    property: Property,
    memory: Option<Id>,
    pub(super) error: Option<Error>,
}
impl State {
    pub fn new() -> Self {
        Self {
            section: Section::Providers,
            draft: None,
            revision: 0,
            offset: 0,
            fields: 0,
            item: 0,
            picking: false,
            property: Property::Value,
            memory: None,
            error: None,
        }
    }
    pub fn clear(&mut self) {
        if let Some(draft) = self.draft.as_mut() {
            match draft {
                Draft::Provider(value) => value.name.clear(),
                Draft::Connection(value) => {
                    value.name.clear();
                    value.host.clear();
                }
                Draft::Request(value) => match &mut value.kind {
                    RequestKind::Http { path, .. } | RequestKind::WebSocket { path, .. } => {
                        path.clear()
                    }
                    RequestKind::Mqtt { topic, .. } => topic.clear(),
                    _ => {}
                },
                Draft::Memory(value) => {
                    value.name.clear();
                    value.initial.erase();
                }
            }
        }
        self.draft = None;
        self.offset = 0;
        self.fields = 0;
        self.item = 0;
        self.picking = false;
        self.memory = None;
        self.error = None;
    }
    pub(super) fn back(&mut self) -> bool {
        if self.picking {
            self.picking = false;
            self.offset = 0;
            true
        } else if self.draft.is_some() {
            self.clear();
            true
        } else {
            false
        }
    }
}
fn next_id(current: Id, ids: impl Iterator<Item = Id> + Clone) -> Result<Id> {
    let count = ids.clone().count();
    if count == 0 {
        return Err(Error::Missing(Id(0)));
    }
    let next = ids
        .clone()
        .position(|id| id == current)
        .map_or(0, |at| (at + 1) % count);
    ids.clone().nth(next).ok_or(Error::Invalid)
}
fn next_optional(current: Option<Id>, ids: impl Iterator<Item = Id>) -> Option<Id> {
    let mut found = current.is_none();
    for id in ids {
        if found {
            return Some(id);
        }
        found = Some(id) == current;
    }
    None
}
fn kind(connection: &Connection) -> RequestKind {
    match connection.transport {
        Transport::Http => RequestKind::Http {
            method: Method::Get,
            path: Text::literal("/"),
        },
        Transport::WebSocket => RequestKind::WebSocket {
            path: Text::literal("/"),
            subscribe: true,
        },
        Transport::Mqtt311 | Transport::Mqtt5 => RequestKind::Mqtt {
            topic: Text::literal("ogen/data"),
            qos: 0,
            subscribe: true,
            retain: false,
        },
        Transport::Tcp => RequestKind::Tcp {
            framing: Framing::LengthPrefixed {
                bytes: 2,
                little_endian: false,
            },
        },
        Transport::ModbusTcp => RequestKind::Modbus {
            unit: 1,
            function: 3,
            address: 0,
            count: 1,
        },
    }
}
fn empty(kind: ValueType) -> Value {
    match kind {
        ValueType::Any => Value::Null,
        ValueType::Boolean => Value::Boolean(false),
        ValueType::Integer => Value::Integer(0),
        ValueType::Decimal => Value::Decimal(0),
        ValueType::Text => Value::Text(alloc::string::String::new()),
        ValueType::Array => Value::Array(Vec::new()),
        ValueType::Object => Value::Object(Vec::new()),
    }
}
pub(crate) fn scalar(text: &str, kind: ValueType) -> Result<Value> {
    Ok(match kind {
        ValueType::Boolean => Value::Boolean(match text {
            "true" | "1" => true,
            "false" | "0" => false,
            _ => return Err(Error::Type),
        }),
        ValueType::Integer => Value::Integer(text.parse().map_err(|_| Error::Type)?),
        ValueType::Decimal => {
            let negative = text.starts_with('-');
            let source = if negative { &text[1..] } else { text };
            let (whole, fraction) = source.split_once('.').unwrap_or((source, ""));
            if whole.is_empty()
                || fraction.len() > 6
                || !whole
                    .bytes()
                    .chain(fraction.bytes())
                    .all(|b| b.is_ascii_digit())
            {
                return Err(Error::Type);
            }
            let whole = whole.parse::<i128>().map_err(|_| Error::Arithmetic)?;
            let fraction = if fraction.is_empty() {
                0
            } else {
                fraction.parse::<i128>().map_err(|_| Error::Type)?
                    * 10i128.pow(6 - fraction.len() as u32)
            };
            let value = whole
                .checked_mul(1_000_000)
                .and_then(|n| n.checked_add(fraction))
                .ok_or(Error::Arithmetic)?;
            Value::Decimal(
                i64::try_from(if negative {
                    value.checked_neg().ok_or(Error::Arithmetic)?
                } else {
                    value
                })
                .map_err(|_| Error::Arithmetic)?,
            )
        }
        ValueType::Text | ValueType::Any => Value::Text(text.into()),
        _ => return Err(Error::Unsupported),
    })
}
fn value_kind(value: &Value) -> ValueType {
    match value {
        Value::Null => ValueType::Any,
        Value::Boolean(_) => ValueType::Boolean,
        Value::Integer(_) => ValueType::Integer,
        Value::Decimal(_) => ValueType::Decimal,
        Value::Text(_) => ValueType::Text,
        Value::Array(_) => ValueType::Array,
        Value::Object(_) => ValueType::Object,
    }
}
pub(crate) fn format_value(value: &Value, label: &mut labels::Label) {
    match value {
        Value::Null => label.format(format_args!("Absent")),
        Value::Boolean(v) => label.format(format_args!("{v}")),
        Value::Integer(v) => label.format(format_args!("{v}")),
        Value::Decimal(v) => {
            let n = v.unsigned_abs();
            label.format(format_args!(
                "{}{}.{:06}",
                if *v < 0 { "-" } else { "" },
                n / 1_000_000,
                n % 1_000_000
            ));
        }
        Value::Text(v) => label.format(format_args!("{v}")),
        Value::Array(v) => label.format(format_args!("{} éléments structurés", v.len())),
        Value::Object(v) => label.format(format_args!("{} champs structurés", v.len())),
    }
}
pub(crate) fn type_label(kind: ValueType) -> &'static str {
    match kind {
        ValueType::Any => "Libre",
        ValueType::Boolean => "Booléen",
        ValueType::Integer => "Entier",
        ValueType::Decimal => "Décimal exact",
        ValueType::Text => "Texte",
        ValueType::Array => "Liste",
        ValueType::Object => "Objet",
    }
}
fn binding_label(binding: &Binding, label: &mut labels::Label) {
    match binding {
        Binding::Constant(value) => format_value(value, label),
        Binding::Source { memory, .. } => label.format(format_args!("Mémoire {}", memory.0)),
        Binding::Formula(formula) => label.format(format_args!("{formula}")),
    }
}
pub(crate) fn set_binding(binding: &mut Binding, text: &str) -> Result<()> {
    *binding = match binding {
        Binding::Constant(value) => Binding::Constant(scalar(text, value_kind(value))?),
        Binding::Formula(_) => Binding::Formula(text.into()),
        Binding::Source { .. } => return Err(Error::Denied),
    };
    Ok(())
}
pub(crate) fn cycle_binding(binding: &mut Binding, project: &Project) -> Result<()> {
    *binding = match binding {
        Binding::Constant(_) => Binding::Source {
            memory: project.memories.first().ok_or(Error::Missing(Id(0)))?.id,
            path: Vec::new(),
        },
        Binding::Source { memory, path } => {
            let next = project
                .memories
                .iter()
                .skip_while(|item| item.id != *memory)
                .nth(1)
                .map(|m| m.id);
            if let Some(memory) = next {
                Binding::Source {
                    memory,
                    path: path.clone(),
                }
            } else {
                Binding::Formula(alloc::format!("${}", memory.0))
            }
        }
        Binding::Formula(_) => Binding::Constant(Value::Text(alloc::string::String::new())),
    };
    Ok(())
}
pub(crate) fn binding_mode(binding: &Binding) -> &'static str {
    match binding {
        Binding::Constant(_) => "Valeur initiale",
        Binding::Source { .. } => "Mémoire liée",
        Binding::Formula(_) => "Formule typée",
    }
}
fn item(memory: &Memory, index: usize) -> Option<&Value> {
    match &memory.initial {
        Value::Array(values) => values.get(index),
        Value::Object(values) => values.get(index).map(|(_, v)| v),
        _ => None,
    }
}
fn item_mut(memory: &mut Memory, index: usize) -> Option<&mut Value> {
    match &mut memory.initial {
        Value::Array(values) => values.get_mut(index),
        Value::Object(values) => values.get_mut(index).map(|(_, v)| v),
        _ => None,
    }
}
fn fields(draft: &Draft) -> &'static [Field] {
    use self::Field::*;
    match draft {
        Draft::Provider(_) => &[Name],
        Draft::Connection(_) => &[
            Name,
            Provider,
            Transport,
            Host,
            Port,
            Tls,
            Cleartext,
            Authentication,
            CredentialSlot,
        ],
        Draft::Request(request) => match request.kind {
            RequestKind::Http { .. } => {
                &[Connection, Method, Path, InputMode, Input, Output, Timeout]
            }
            RequestKind::WebSocket { .. } => &[
                Connection, Path, Subscribe, InputMode, Input, Output, Timeout,
            ],
            RequestKind::Mqtt { .. } => &[
                Connection, Path, Subscribe, Qos, Retain, InputMode, Input, Output, Timeout,
            ],
            RequestKind::Tcp { .. } => &[
                Connection,
                Framing,
                FrameSize,
                LittleEndian,
                InputMode,
                Input,
                Output,
                Timeout,
            ],
            RequestKind::Modbus { .. } => &[
                Connection, Unit, Function, Address, Count, InputMode, Input, Output, Timeout,
            ],
        },
        Draft::Memory(memory) => match memory.initial {
            Value::Array(_) => &[Name, Provider, Type, Persistent, ItemType, Item],
            Value::Object(_) => &[Name, Provider, Type, Persistent, ItemKey, ItemType, Item],
            _ => &[Name, Provider, Type, Initial, Persistent],
        },
    }
}
fn field_label(field: Field) -> &'static str {
    use self::Field::*;
    match field {
        Name => "Nom",
        Provider => "Source",
        Transport => "Protocole",
        Host => "Hôte",
        Port => "Port",
        Tls => "TLS",
        Cleartext => "Transport non chiffré",
        Authentication => "Authentification",
        CredentialSlot => "Emplacement logique d’identifiant",
        Connection => "Connexion",
        Method => "Méthode HTTP",
        Path => "Chemin ou sujet",
        Subscribe => "Abonnement en lecture",
        Qos => "Qualité MQTT",
        Retain => "Rétention MQTT",
        Framing => "Découpage TCP",
        FrameSize => "Taille ou octets du préfixe",
        LittleEndian => "Ordre des octets",
        Unit => "Unité Modbus",
        Function => "Fonction Modbus",
        Address => "Adresse Modbus",
        Count => "Nombre Modbus",
        Timeout => "Délai maximum en ms",
        Output => "Mémoire de sortie",
        InputMode => "Source de l’entrée",
        Input => "Valeur ou formule d’entrée",
        Type => "Type de la mémoire",
        Initial => "Valeur initiale",
        Persistent => "Conserver dans le coffre",
        ItemType => "Type de l’élément",
        Item => "Valeur de l’élément",
        ItemKey => "Nom du champ",
        Property => "Propriété de l’élément",
        Memory => "Mémoire liée",
    }
}
impl Editor {
    pub(crate) fn work_rect(&self) -> Rect {
        let y = if self.layout.desktop { 68 } else { 132 };
        Rect::new(
            12,
            y,
            self.viewport.width - 24,
            self.viewport.height - y - 80,
        )
    }
    fn data_rows(&self) -> usize {
        usize::from(self.work_rect().h.saturating_sub(48) / 60)
            .clamp(1, if self.segmented { 8 } else { 5 })
    }
    fn data_count(&self) -> usize {
        let p = self.workspace.project();
        match self.data.section {
            Section::Providers => p.providers.len(),
            Section::Connections => p.connections.len(),
            Section::Requests => p.requests.len(),
            Section::Memories => p.memories.len(),
            Section::Bindings => 2,
        }
    }
    fn data_new(&mut self) -> Result<()> {
        let p = self.workspace.project();
        let id = p.next_id()?;
        let provider = p.providers.first().ok_or(Error::Invalid)?.id;
        self.data.draft = Some(match self.data.section {
            Section::Providers => Draft::Provider(Provider {
                id,
                name: Text::literal("Nouvelle source"),
            }),
            Section::Connections => Draft::Connection(Connection {
                id,
                provider,
                name: Text::literal("Connexion"),
                transport: Transport::Http,
                host: Text::EMPTY,
                port: 443,
                tls: true,
                allow_cleartext: false,
                authentication: Authentication::None,
            }),
            Section::Requests => Draft::Request(Request {
                id,
                connection: p.connections.first().ok_or(Error::Missing(Id(0)))?.id,
                kind: kind(p.connections.first().ok_or(Error::Invalid)?),
                input: Binding::Constant(Value::Text(alloc::string::String::new())),
                output: None,
                timeout_ms: 5000,
            }),
            Section::Memories => Draft::Memory(Memory {
                id,
                provider,
                name: Text::literal("Valeur"),
                kind: ValueType::Text,
                initial: Value::Text(alloc::string::String::new()),
                persistent: false,
            }),
            Section::Bindings => return Err(Error::Invalid),
        });
        self.data.revision = p.revision;
        self.data.fields = 0;
        self.data.item = 0;
        Ok(())
    }
    pub(crate) fn data_intent(&mut self, intent: Intent) -> Result<Vec<Effect>> {
        let result = self.data_action(intent);
        self.data.error = result.as_ref().err().copied();
        if result.is_err() {
            let _ = self.changed();
        }
        result
    }
    fn data_action(&mut self, intent: Intent) -> Result<Vec<Effect>> {
        if !self.active {
            return Err(Error::Denied);
        }
        let p = self.workspace.project();
        if !matches!(
            intent,
            Intent::Section(_)
                | Intent::Select(_)
                | Intent::Cancel
                | Intent::Page(_)
                | Intent::NextValue(_)
        ) && self.mode != Mode::Edit
        {
            return Err(Error::Denied);
        }
        match intent {
            Intent::Section(section) => {
                self.data.clear();
                self.data.section = section;
                self.panel = Panel::Data;
            }
            Intent::New => self.data_new()?,
            Intent::Select(id) => {
                self.data.draft = Some(match self.data.section {
                    Section::Providers => Draft::Provider(
                        p.providers
                            .iter()
                            .find(|v| v.id == id)
                            .ok_or(Error::Missing(id))?
                            .clone(),
                    ),
                    Section::Connections => Draft::Connection(
                        p.connections
                            .iter()
                            .find(|v| v.id == id)
                            .ok_or(Error::Missing(id))?
                            .clone(),
                    ),
                    Section::Requests => Draft::Request(
                        p.requests
                            .iter()
                            .find(|v| v.id == id)
                            .ok_or(Error::Missing(id))?
                            .clone(),
                    ),
                    Section::Memories => Draft::Memory(
                        p.memories
                            .iter()
                            .find(|v| v.id == id)
                            .ok_or(Error::Missing(id))?
                            .clone(),
                    ),
                    Section::Bindings => return Err(Error::Invalid),
                });
                self.data.revision = p.revision;
                self.data.fields = 0;
                self.data.item = 0;
            }
            Intent::Cancel => self.data.clear(),
            Intent::Page(delta) => {
                let rows = self.data_rows();
                let count = if self.data.picking {
                    5
                } else {
                    self.data
                        .draft
                        .as_ref()
                        .map_or_else(|| self.data_count(), |draft| fields(draft).len())
                };
                let position = if self.data.draft.is_some() && !self.data.picking {
                    &mut self.data.fields
                } else {
                    &mut self.data.offset
                };
                *position = if delta < 0 {
                    position.saturating_sub(rows)
                } else {
                    (*position + rows).min(count.saturating_sub(1) / rows * rows)
                };
            }
            Intent::Set(field, text) => {
                self.data_set(field, text)?;
            }
            Intent::Cycle(field) => {
                self.data_cycle(field)?;
            }
            Intent::ConfigureCredential => {
                let Draft::Connection(connection) =
                    self.data.draft.as_ref().ok_or(Error::Invalid)?
                else {
                    return Err(Error::Invalid);
                };
                if self.data.revision != p.revision
                    || !p.connections.iter().any(|saved| saved == connection)
                {
                    return Err(Error::Stale);
                }
                if !credential_supported(connection) {
                    return Err(Error::Unsupported);
                }
                let (slot, kind) = match connection.authentication {
                    Authentication::Bearer(slot) => (slot, CredentialKind::Bearer),
                    Authentication::Basic(slot) => (slot, CredentialKind::Basic),
                    _ => return Err(Error::Unsupported),
                };
                if slot == 0 {
                    return Err(Error::Invalid);
                }
                return Ok(vec![Effect::ConfigureCredential {
                    connection: connection.id,
                    slot,
                    kind,
                }]);
            }
            Intent::Apply => {
                if self.data.revision != p.revision {
                    return Err(Error::Stale);
                }
                let command = match self.data.draft.as_ref().ok_or(Error::Invalid)? {
                    Draft::Provider(v) => Command::SetProvider(v.clone()),
                    Draft::Connection(v) => Command::SetConnection(v.clone()),
                    Draft::Request(v) => Command::SetRequest(v.clone()),
                    Draft::Memory(v) => Command::SetMemory(v.clone()),
                };
                if match &command {
                    Command::SetProvider(v) => v.name.as_str().trim().is_empty(),
                    Command::SetConnection(v) => v.name.as_str().trim().is_empty(),
                    Command::SetMemory(v) => v.name.as_str().trim().is_empty(),
                    _ => false,
                } {
                    return Err(Error::Invalid);
                }
                self.workspace.apply(self.data.revision, &[command])?;
                self.data.clear();
                return self.edited();
            }
            Intent::AppendValue => {
                let Draft::Memory(memory) = self.data.draft.as_mut().ok_or(Error::Invalid)? else {
                    return Err(Error::Type);
                };
                match &mut memory.initial {
                    Value::Array(values) => {
                        if values.len() >= value::VALUE_ITEMS - 1 {
                            return Err(Error::Capacity);
                        }
                        values.push(Value::Text(alloc::string::String::new()));
                        self.data.item = values.len() - 1;
                    }
                    Value::Object(values) => {
                        if values.len() >= value::VALUE_ITEMS - 1 {
                            return Err(Error::Capacity);
                        }
                        let key = alloc::format!("champ{}", values.len() + 1);
                        if values.iter().any(|(name, _)| *name == key) {
                            return Err(Error::Invalid);
                        }
                        values.push((key, Value::Text(alloc::string::String::new())));
                        self.data.item = values.len() - 1;
                    }
                    _ => return Err(Error::Type),
                }
            }
            Intent::RemoveValue => {
                let Draft::Memory(memory) = self.data.draft.as_mut().ok_or(Error::Invalid)? else {
                    return Err(Error::Type);
                };
                match &mut memory.initial {
                    Value::Array(values) => {
                        if self.data.item >= values.len() {
                            return Err(Error::Invalid);
                        }
                        values.remove(self.data.item);
                        self.data.item = self.data.item.saturating_sub(1);
                    }
                    Value::Object(values) => {
                        if self.data.item >= values.len() {
                            return Err(Error::Invalid);
                        }
                        let (key, mut value) = values.remove(self.data.item);
                        let mut bytes = key.into_bytes();
                        bytes.fill(0);
                        value.erase();
                        self.data.item = self.data.item.saturating_sub(1);
                    }
                    _ => return Err(Error::Type),
                }
            }
            Intent::NextValue(delta) => {
                let Draft::Memory(memory) = self.data.draft.as_ref().ok_or(Error::Invalid)? else {
                    return Err(Error::Type);
                };
                let count = match &memory.initial {
                    Value::Array(v) => v.len(),
                    Value::Object(v) => v.len(),
                    _ => return Err(Error::Type),
                };
                self.data.item = (self.data.item as i32 + i32::from(delta))
                    .clamp(0, count.saturating_sub(1) as i32)
                    as usize;
            }
            Intent::BindSelected { property, memory } => {
                let node = self.selected.ok_or(Error::Invalid)?;
                return self.apply_commands(
                    p.revision,
                    &[Command::SetProperty {
                        node,
                        property,
                        value: Binding::Source {
                            memory,
                            path: Vec::new(),
                        },
                    }],
                );
            }
        }
        self.changed()?;
        Ok(Vec::new())
    }
    fn data_set(&mut self, field: Field, text: Text<96>) -> Result<()> {
        let source = text.as_str();
        match self.data.draft.as_mut().ok_or(Error::Invalid)? {
            Draft::Provider(v) => {
                if field == Field::Name {
                    v.name = Text::new(source).map_err(|_| Error::Capacity)?;
                } else {
                    return Err(Error::Invalid);
                }
            }
            Draft::Connection(v) => match field {
                Field::Name => v.name = Text::new(source).map_err(|_| Error::Capacity)?,
                Field::Host => v.host = Text::new(source).map_err(|_| Error::Capacity)?,
                Field::Port => v.port = source.parse().map_err(|_| Error::Type)?,
                Field::CredentialSlot => {
                    let slot = source.parse().map_err(|_| Error::Type)?;
                    if slot == 0 {
                        return Err(Error::Invalid);
                    }
                    v.authentication = match v.authentication {
                        Authentication::Bearer(_) => Authentication::Bearer(slot),
                        Authentication::Basic(_) => Authentication::Basic(slot),
                        Authentication::ClientCertificate(_) => {
                            Authentication::ClientCertificate(slot)
                        }
                        Authentication::None => return Err(Error::Denied),
                    }
                }
                _ => return Err(Error::Invalid),
            },
            Draft::Request(v) => match field {
                Field::Path => match &mut v.kind {
                    RequestKind::Http { path, .. } | RequestKind::WebSocket { path, .. } => {
                        *path = Text::new(source).map_err(|_| Error::Capacity)?
                    }
                    RequestKind::Mqtt { topic, .. } => {
                        *topic = Text::new(source).map_err(|_| Error::Capacity)?
                    }
                    _ => return Err(Error::Invalid),
                },
                Field::Timeout => v.timeout_ms = source.parse().map_err(|_| Error::Type)?,
                Field::Input => set_binding(&mut v.input, source)?,
                Field::FrameSize => {
                    if let RequestKind::Tcp { framing } = &mut v.kind {
                        *framing = match *framing {
                            Framing::Delimited(_) => {
                                Framing::Delimited(source.parse().map_err(|_| Error::Type)?)
                            }
                            Framing::Fixed(_) => {
                                Framing::Fixed(source.parse().map_err(|_| Error::Type)?)
                            }
                            Framing::LengthPrefixed { little_endian, .. } => {
                                Framing::LengthPrefixed {
                                    bytes: source.parse().map_err(|_| Error::Type)?,
                                    little_endian,
                                }
                            }
                        };
                    } else {
                        return Err(Error::Type);
                    }
                }
                Field::Unit | Field::Function | Field::Address | Field::Count => {
                    if let RequestKind::Modbus {
                        unit,
                        function,
                        address,
                        count,
                    } = &mut v.kind
                    {
                        match field {
                            Field::Unit => *unit = source.parse().map_err(|_| Error::Type)?,
                            Field::Function => {
                                *function = source.parse().map_err(|_| Error::Type)?
                            }
                            Field::Address => *address = source.parse().map_err(|_| Error::Type)?,
                            Field::Count => *count = source.parse().map_err(|_| Error::Type)?,
                            _ => {}
                        }
                    } else {
                        return Err(Error::Type);
                    }
                }
                _ => return Err(Error::Invalid),
            },
            Draft::Memory(v) => match field {
                Field::Name => v.name = Text::new(source).map_err(|_| Error::Capacity)?,
                Field::Initial => v.initial = scalar(source, v.kind)?,
                Field::Item => {
                    let value = item_mut(v, self.data.item).ok_or(Error::Invalid)?;
                    *value = scalar(source, value_kind(value))?;
                }
                Field::ItemKey => {
                    if let Value::Object(values) = &mut v.initial {
                        if source.is_empty()
                            || values
                                .iter()
                                .enumerate()
                                .any(|(i, (key, _))| i != self.data.item && key == source)
                        {
                            return Err(Error::Invalid);
                        }
                        let entry = values.get_mut(self.data.item).ok_or(Error::Invalid)?;
                        entry.0 = source.to_string();
                    } else {
                        return Err(Error::Type);
                    }
                }
                _ => return Err(Error::Invalid),
            },
        }
        Ok(())
    }
    fn data_cycle(&mut self, field: Field) -> Result<()> {
        let p = self.workspace.project();
        if self.data.section == Section::Bindings {
            match field {
                Field::Memory => {
                    self.data.memory =
                        next_optional(self.data.memory, p.memories.iter().map(|m| m.id))
                }
                Field::Property => {
                    self.data.property = match self.data.property {
                        Property::Value => Property::Content,
                        Property::Content => Property::Visible,
                        Property::Visible => Property::Enabled,
                        Property::Enabled => Property::Minimum,
                        Property::Minimum => Property::Maximum,
                        Property::Maximum => Property::Value,
                    }
                }
                _ => return Err(Error::Invalid),
            }
            return Ok(());
        }
        match self.data.draft.as_mut().ok_or(Error::Invalid)? {
            Draft::Provider(_) => return Err(Error::Invalid),
            Draft::Connection(v) => match field {
                Field::Provider => {
                    v.provider = next_id(v.provider, p.providers.iter().map(|v| v.id))?
                }
                Field::Transport => {
                    v.transport = match v.transport {
                        Transport::Http => Transport::WebSocket,
                        Transport::WebSocket => Transport::Mqtt311,
                        Transport::Mqtt311 => Transport::Mqtt5,
                        Transport::Mqtt5 => Transport::Tcp,
                        Transport::Tcp => Transport::ModbusTcp,
                        Transport::ModbusTcp => Transport::Http,
                    };
                    v.tls = v.transport != Transport::ModbusTcp;
                    v.allow_cleartext = false;
                    v.port = match v.transport {
                        Transport::Mqtt311 | Transport::Mqtt5 => 8883,
                        Transport::ModbusTcp => 502,
                        _ => 443,
                    };
                    if !v.tls {
                        v.authentication = Authentication::None;
                    }
                }
                Field::Tls if v.transport != Transport::ModbusTcp => {
                    v.tls = !v.tls;
                    if !v.tls {
                        v.authentication = Authentication::None;
                    }
                }
                Field::Cleartext => v.allow_cleartext = !v.allow_cleartext,
                Field::Authentication
                    if v.tls
                        && matches!(
                            v.transport,
                            Transport::Http
                                | Transport::WebSocket
                                | Transport::Mqtt311
                                | Transport::Mqtt5
                        ) =>
                {
                    v.authentication = match v.authentication {
                        Authentication::None => {
                            if matches!(v.transport, Transport::Mqtt311 | Transport::Mqtt5) {
                                Authentication::Basic(1)
                            } else {
                                Authentication::Bearer(1)
                            }
                        }
                        Authentication::Bearer(slot) => Authentication::Basic(slot),
                        Authentication::Basic(_) => Authentication::None,
                        Authentication::ClientCertificate(_) => Authentication::None,
                    }
                }
                _ => return Err(Error::Denied),
            },
            Draft::Request(v) => match field {
                Field::Connection => {
                    v.connection = next_id(v.connection, p.connections.iter().map(|c| c.id))?;
                    v.kind = kind(
                        p.connections
                            .iter()
                            .find(|c| c.id == v.connection)
                            .ok_or(Error::Invalid)?,
                    );
                }
                Field::Method => {
                    if let RequestKind::Http { method, .. } = &mut v.kind {
                        *method = match method {
                            Method::Get => Method::Post,
                            Method::Post => Method::Put,
                            Method::Put => Method::Patch,
                            Method::Patch => Method::Delete,
                            Method::Delete => Method::Get,
                        };
                    } else {
                        return Err(Error::Type);
                    }
                }
                Field::Subscribe => match &mut v.kind {
                    RequestKind::WebSocket { subscribe, .. }
                    | RequestKind::Mqtt { subscribe, .. } => *subscribe = !*subscribe,
                    _ => return Err(Error::Type),
                },
                Field::Qos => {
                    if let RequestKind::Mqtt { qos, .. } = &mut v.kind {
                        *qos = (*qos + 1) % 3;
                    } else {
                        return Err(Error::Type);
                    }
                }
                Field::Retain => {
                    if let RequestKind::Mqtt { retain, .. } = &mut v.kind {
                        *retain = !*retain;
                    } else {
                        return Err(Error::Type);
                    }
                }
                Field::Framing => {
                    if let RequestKind::Tcp { framing } = &mut v.kind {
                        *framing = match framing {
                            Framing::Delimited(_) => Framing::Fixed(1),
                            Framing::Fixed(_) => Framing::LengthPrefixed {
                                bytes: 2,
                                little_endian: false,
                            },
                            Framing::LengthPrefixed { .. } => Framing::Delimited(b'\n'),
                        };
                    } else {
                        return Err(Error::Type);
                    }
                }
                Field::LittleEndian => {
                    if let RequestKind::Tcp {
                        framing: Framing::LengthPrefixed { little_endian, .. },
                    } = &mut v.kind
                    {
                        *little_endian = !*little_endian;
                    } else {
                        return Err(Error::Type);
                    }
                }
                Field::Output => {
                    v.output = next_optional(v.output, p.memories.iter().map(|m| m.id))
                }
                Field::InputMode => cycle_binding(&mut v.input, p)?,
                _ => return Err(Error::Invalid),
            },
            Draft::Memory(v) => match field {
                Field::Provider => {
                    v.provider = next_id(v.provider, p.providers.iter().map(|v| v.id))?
                }
                Field::Persistent => v.persistent = !v.persistent,
                Field::Type => {
                    v.kind = match v.kind {
                        ValueType::Any => ValueType::Boolean,
                        ValueType::Boolean => ValueType::Integer,
                        ValueType::Integer => ValueType::Decimal,
                        ValueType::Decimal => ValueType::Text,
                        ValueType::Text => ValueType::Array,
                        ValueType::Array => ValueType::Object,
                        ValueType::Object => ValueType::Any,
                    };
                    v.initial = empty(v.kind);
                    self.data.item = 0;
                    self.data.fields = 0;
                }
                Field::ItemType => {
                    let value = item_mut(v, self.data.item).ok_or(Error::Invalid)?;
                    *value = empty(match value_kind(value) {
                        ValueType::Boolean => ValueType::Integer,
                        ValueType::Integer => ValueType::Decimal,
                        ValueType::Decimal => ValueType::Text,
                        _ => ValueType::Boolean,
                    });
                }
                _ => return Err(Error::Invalid),
            },
        }
        Ok(())
    }
    pub(crate) fn data_text(&mut self, id: u16, text: Text<96>) -> Result<Vec<Effect>> {
        let field = self
            .data
            .draft
            .as_ref()
            .and_then(|draft| {
                fields(draft)
                    .iter()
                    .copied()
                    .find(|f| 4100 + *f as u16 == id)
            })
            .ok_or(Error::Invalid)?;
        self.data_intent(Intent::Set(field, text))
    }
    pub(crate) fn data_activate(&mut self, id: u16) -> Result<Vec<Effect>> {
        let intent = match id {
            4000 => {
                self.data.picking = !self.data.picking;
                self.data.offset = 0;
                self.changed()?;
                return Ok(Vec::new());
            }
            4001 => Intent::New,
            4002 => Intent::Apply,
            4003 => Intent::Cancel,
            4004 => Intent::AppendValue,
            4005 => Intent::RemoveValue,
            4006 => Intent::NextValue(-1),
            4007 => Intent::NextValue(1),
            4008 => Intent::BindSelected {
                property: self.data.property,
                memory: self.data.memory.ok_or(Error::Missing(Id(0)))?,
            },
            4009 => Intent::ConfigureCredential,
            4020..=4024 => Intent::Section(Section::ALL[usize::from(id - 4020)]),
            4050..=4057 => {
                let index = self.data.offset + usize::from(id - 4050);
                let p = self.workspace.project();
                let id = match self.data.section {
                    Section::Providers => p.providers.get(index).map(|v| v.id),
                    Section::Connections => p.connections.get(index).map(|v| v.id),
                    Section::Requests => p.requests.get(index).map(|v| v.id),
                    Section::Memories => p.memories.get(index).map(|v| v.id),
                    Section::Bindings => None,
                }
                .ok_or(Error::Invalid)?;
                Intent::Select(id)
            }
            4200..=4233 => {
                let field = if self.data.section == Section::Bindings {
                    if id == 4232 {
                        Field::Property
                    } else {
                        Field::Memory
                    }
                } else {
                    *fields(self.data.draft.as_ref().ok_or(Error::Invalid)?)
                        .iter()
                        .find(|f| 4200 + **f as u16 == id)
                        .ok_or(Error::Invalid)?
                };
                Intent::Cycle(field)
            }
            _ => return Err(Error::Invalid),
        };
        self.data_intent(intent)
    }
}
