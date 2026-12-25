use crate::{Error, Result, Value};
use alloc::{string::String, vec, vec::Vec};
use gen_app_contract::{Permissions, Text};
use zeroize::Zeroize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Id(pub u32);
impl Id {
    pub fn validate(self) -> Result<()> {
        if self.0 == 0 {
            Err(Error::Invalid)
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Axis {
    Row,
    Column,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Layout {
    Flow { axis: Axis, gap: u16, padding: u16 },
    Canvas,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Placement {
    Root,
    Flow {
        /// Zero keeps the intrinsic minimum; positive weight shares free space.
        weight: u16,
        minimum: [u16; 2],
    },
    Absolute {
        x: u16,
        y: u16,
        width: u16,
        height: u16,
        layer: u16,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Component {
    Container(Layout),
    Text,
    Button,
    Input,
    Toggle,
    Slider,
    Image,
    Gauge,
    Chart,
    List,
    Table,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Property {
    Content,
    Value,
    Visible,
    Enabled,
    Minimum,
    Maximum,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Binding {
    Constant(Value),
    Source { memory: Id, path: Vec<String> },
    Formula(String),
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Node {
    pub id: Id,
    pub parent: Option<Id>,
    pub placement: Placement,
    pub component: Component,
    pub label: Text<96>,
    pub properties: Vec<(Property, Binding)>,
    pub action: Option<Id>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Page {
    pub id: Id,
    pub title: Text<48>,
    pub root: Id,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Transport {
    Http,
    WebSocket,
    Mqtt311,
    Mqtt5,
    Tcp,
    ModbusTcp,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Authentication {
    None,
    Bearer(u16),
    Basic(u16),
    ClientCertificate(u16),
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Connection {
    pub id: Id,
    pub provider: Id,
    pub name: Text<48>,
    pub transport: Transport,
    pub host: Text<253>,
    pub port: u16,
    pub tls: bool,
    pub allow_cleartext: bool,
    /// Logical credential slot, not a vault identifier or secret.
    pub authentication: Authentication,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Provider {
    pub id: Id,
    pub name: Text<48>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RequestKind {
    Http {
        method: Method,
        path: Text<253>,
    },
    WebSocket {
        path: Text<253>,
        subscribe: bool,
    },
    Mqtt {
        topic: Text<253>,
        qos: u8,
        subscribe: bool,
        retain: bool,
    },
    Tcp {
        framing: Framing,
    },
    Modbus {
        unit: u8,
        function: u8,
        address: u16,
        count: u16,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Framing {
    Delimited(u8),
    Fixed(u16),
    LengthPrefixed { bytes: u8, little_endian: bool },
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    pub id: Id,
    pub connection: Id,
    pub kind: RequestKind,
    pub input: Binding,
    pub output: Option<Id>,
    pub timeout_ms: u32,
}
impl Request {
    pub fn mutation(&self) -> bool {
        match self.kind {
            RequestKind::Http { method, .. } => method != Method::Get,
            RequestKind::WebSocket { subscribe, .. } | RequestKind::Mqtt { subscribe, .. } => {
                !subscribe
            }
            RequestKind::Modbus { function, .. } => !matches!(function, 1..=4),
            RequestKind::Tcp { .. } => true,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ValueType {
    Any,
    Boolean,
    Integer,
    Decimal,
    Text,
    Array,
    Object,
}
impl ValueType {
    pub fn accepts(self, value: &Value) -> bool {
        matches!(
            (self, value),
            (Self::Any, _)
                | (Self::Boolean, Value::Boolean(_))
                | (Self::Integer, Value::Integer(_))
                | (Self::Decimal, Value::Decimal(_) | Value::Integer(_))
                | (Self::Text, Value::Text(_))
                | (Self::Array, Value::Array(_))
                | (Self::Object, Value::Object(_))
        )
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Memory {
    pub id: Id,
    pub provider: Id,
    pub name: Text<48>,
    pub kind: ValueType,
    pub initial: Value,
    pub persistent: bool,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Step {
    Set {
        memory: Id,
        value: Binding,
    },
    Request(Id),
    Call(Id),
    Navigate(Id),
    Notify {
        title: Text<48>,
        body: Binding,
    },
    Delay(u32),
    Condition {
        value: Binding,
        when_true: Vec<Step>,
        when_false: Vec<Step>,
    },
    Parallel(Vec<Step>),
}
impl Drop for Step {
    fn drop(&mut self) {
        if let Self::Notify { title, .. } = self {
            title.clear();
        }
        // Owned bindings and child steps erase themselves before deallocation.
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Controller {
    pub id: Id,
    pub provider: Id,
    pub name: Text<48>,
    pub steps: Vec<Step>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Project {
    pub id: [u8; 32],
    pub revision: u64,
    pub name: Text<48>,
    pub bundle: Text<64>,
    pub version: u64,
    /// Never recycled, including after deletion/undo.
    pub serial: u32,
    pub entry: Id,
    pub pages: Vec<Page>,
    pub nodes: Vec<Node>,
    pub providers: Vec<Provider>,
    pub connections: Vec<Connection>,
    pub requests: Vec<Request>,
    pub memories: Vec<Memory>,
    pub controllers: Vec<Controller>,
}
impl Project {
    pub fn new(id: [u8; 32], bundle: &str, name: &str) -> Result<Self> {
        let text = |s| Text::new(s).map_err(|_| Error::Invalid);
        let project = Self {
            id,
            revision: 1,
            version: 1,
            serial: 3,
            bundle: Text::new(bundle).map_err(|_| Error::Invalid)?,
            name: text(name)?,
            entry: Id(1),
            pages: vec![Page {
                id: Id(1),
                title: text(name)?,
                root: Id(2),
            }],
            nodes: vec![Node {
                id: Id(2),
                parent: None,
                placement: Placement::Root,
                component: Component::Container(Layout::Flow {
                    axis: Axis::Column,
                    gap: 12,
                    padding: 16,
                }),
                label: Text::EMPTY,
                properties: vec![],
                action: None,
            }],
            providers: vec![Provider {
                id: Id(3),
                name: text("Principal")?,
            }],
            connections: vec![],
            requests: vec![],
            memories: vec![],
            controllers: vec![],
        };
        crate::validate::project(&project)?;
        Ok(project)
    }
    pub fn next_id(&self) -> Result<Id> {
        self.serial.checked_add(1).map(Id).ok_or(Error::Capacity)
    }
    pub fn permissions(&self) -> Permissions {
        use gen_app_contract::Resource;
        let mut permissions = Permissions::NONE;
        if !self.connections.is_empty() {
            permissions = permissions.with(Resource::Internet);
        }
        fn notifications(steps: &[Step], depth: usize) -> bool {
            // Invalid, caller-constructed projects cannot recurse without bound.
            if depth >= crate::DEPTH_LIMIT {
                return true;
            }
            steps.iter().any(|s| match s {
                Step::Notify { .. } => true,
                Step::Condition {
                    when_true,
                    when_false,
                    ..
                } => notifications(when_true, depth + 1) || notifications(when_false, depth + 1),
                Step::Parallel(steps) => notifications(steps, depth + 1),
                _ => false,
            })
        }
        if self.controllers.iter().any(|c| notifications(&c.steps, 0)) {
            permissions = permissions.with(Resource::Notifications);
        }
        permissions
    }
}
impl Drop for Binding {
    fn drop(&mut self) {
        match self {
            Self::Constant(v) => v.erase(),
            Self::Source { path, .. } => {
                for key in path {
                    key.zeroize();
                }
            }
            Self::Formula(source) => source.zeroize(),
        }
    }
}
impl Drop for Node {
    fn drop(&mut self) {
        self.label.clear();
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        self.name.clear();
        self.bundle.clear();
        self.id.zeroize();
        for p in &mut self.pages {
            p.title.clear();
        }
        for p in &mut self.providers {
            p.name.clear();
        }
        for c in &mut self.connections {
            c.name.clear();
            c.host.clear();
        }
        for r in &mut self.requests {
            match &mut r.kind {
                RequestKind::Http { path, .. } | RequestKind::WebSocket { path, .. } => {
                    path.clear()
                }
                RequestKind::Mqtt { topic, .. } => topic.clear(),
                _ => {}
            }
        }
        for m in &mut self.memories {
            m.name.clear();
        }
        fn erase_steps(steps: &mut [Step]) {
            for step in steps {
                match step {
                    Step::Notify { title, .. } => title.clear(),
                    Step::Condition {
                        when_true,
                        when_false,
                        ..
                    } => {
                        erase_steps(when_true);
                        erase_steps(when_false);
                    }
                    Step::Parallel(v) => erase_steps(v),
                    _ => {}
                }
            }
        }
        for c in &mut self.controllers {
            c.name.clear();
            erase_steps(&mut c.steps);
        }
    }
}
