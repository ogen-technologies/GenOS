//! Canonical, length-delimited project encoding. Every allocation is charged
//! before reservation; unknown tags, excessive nesting and trailing data fail.
use crate::*;
use alloc::{string::String, vec::Vec};
use gen_app_contract::Text;
pub mod values;

const MAGIC: &[u8; 8] = b"OGPJ\0\x01\0\0";
const OWNED_LIMIT: usize = 4 * DOCUMENT_BYTES;
pub fn encode(project: &Project) -> Result<Vec<u8>> {
    validate::project(project)?;
    let mut encoder = Encoder(Vec::new());
    encoder.raw(MAGIC)?;
    project.put(&mut encoder)?;
    Ok(encoder.0)
}
pub fn decode(bytes: &[u8]) -> Result<Project> {
    if bytes.len() > DOCUMENT_BYTES || !bytes.starts_with(MAGIC) {
        return Err(Error::Invalid);
    }
    let mut reader = Reader {
        bytes: &bytes[8..],
        used: core::mem::size_of::<Project>(),
        depth: 0,
    };
    let project = Project::get(&mut reader)?;
    if !reader.bytes.is_empty() {
        return Err(Error::Invalid);
    }
    validate::project(&project)?;
    Ok(project)
}
pub fn owned_bytes(project: &Project) -> usize {
    core::mem::size_of::<Project>() + project.heap()
}

struct Encoder(Vec<u8>);
impl Encoder {
    fn raw(&mut self, bytes: &[u8]) -> Result<()> {
        if self
            .0
            .len()
            .checked_add(bytes.len())
            .is_none_or(|n| n > DOCUMENT_BYTES)
        {
            return Err(Error::Capacity);
        }
        self.0
            .try_reserve(bytes.len())
            .map_err(|_| Error::Capacity)?;
        self.0.extend_from_slice(bytes);
        Ok(())
    }
}
struct Reader<'a> {
    bytes: &'a [u8],
    used: usize,
    depth: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let bytes = self.bytes.get(..len).ok_or(Error::Invalid)?;
        self.bytes = &self.bytes[len..];
        Ok(bytes)
    }
    fn claim(&mut self, bytes: usize) -> Result<()> {
        self.used = self.used.checked_add(bytes).ok_or(Error::Capacity)?;
        if self.used > OWNED_LIMIT {
            return Err(Error::Capacity);
        }
        Ok(())
    }
}
trait Wire: Sized {
    fn put(&self, encoder: &mut Encoder) -> Result<()>;
    fn get(reader: &mut Reader<'_>) -> Result<Self>;
    fn heap(&self) -> usize {
        0
    }
}
macro_rules! number {
    ($t:ty,$n:literal) => {
        impl Wire for $t {
            fn put(&self, e: &mut Encoder) -> Result<()> {
                e.raw(&self.to_le_bytes())
            }
            fn get(r: &mut Reader<'_>) -> Result<Self> {
                Ok(Self::from_le_bytes(
                    r.take($n)?.try_into().map_err(|_| Error::Invalid)?,
                ))
            }
        }
    };
}
number!(u8, 1);
number!(u16, 2);
number!(u32, 4);
number!(u64, 8);
number!(i64, 8);
impl Wire for bool {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        u8::from(*self).put(e)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        match u8::get(r)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::Invalid),
        }
    }
}
impl<const N: usize> Wire for [u8; N] {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        e.raw(self)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        r.take(N)?.try_into().map_err(|_| Error::Invalid)
    }
}
impl Wire for [u16; 2] {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        self[0].put(e)?;
        self[1].put(e)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        Ok([u16::get(r)?, u16::get(r)?])
    }
}
impl<const N: usize> Wire for Text<N> {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        (self.as_str().len() as u16).put(e)?;
        e.raw(self.as_str().as_bytes())
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let n = usize::from(u16::get(r)?);
        if n > N {
            return Err(Error::Capacity);
        }
        Self::new(core::str::from_utf8(r.take(n)?).map_err(|_| Error::Invalid)?)
            .map_err(|_| Error::Invalid)
    }
}
impl Wire for String {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        u32::try_from(self.len())
            .map_err(|_| Error::Capacity)?
            .put(e)?;
        e.raw(self.as_bytes())
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let n = u32::get(r)? as usize;
        if n > value::VALUE_BYTES {
            return Err(Error::Capacity);
        }
        r.claim(n)?;
        let bytes = r.take(n)?;
        let text = core::str::from_utf8(bytes).map_err(|_| Error::Invalid)?;
        let mut out = Self::new();
        out.try_reserve_exact(n).map_err(|_| Error::Capacity)?;
        out.push_str(text);
        Ok(out)
    }
    fn heap(&self) -> usize {
        self.capacity()
    }
}
impl<T: Wire> Wire for Vec<T> {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        if self.len() > NODE_LIMIT {
            return Err(Error::Capacity);
        }
        (self.len() as u16).put(e)?;
        for v in self {
            v.put(e)?;
        }
        Ok(())
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let n = usize::from(u16::get(r)?);
        if n > NODE_LIMIT || r.depth >= 32 {
            return Err(Error::Capacity);
        }
        r.claim(
            n.checked_mul(core::mem::size_of::<T>())
                .ok_or(Error::Capacity)?,
        )?;
        let mut out = Self::new();
        out.try_reserve_exact(n).map_err(|_| Error::Capacity)?;
        r.depth += 1;
        for _ in 0..n {
            out.push(T::get(r)?);
        }
        r.depth -= 1;
        Ok(out)
    }
    fn heap(&self) -> usize {
        self.capacity() * core::mem::size_of::<T>() + self.iter().map(Wire::heap).sum::<usize>()
    }
}
impl<T: Wire> Wire for Option<T> {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        match self {
            None => 0u8.put(e),
            Some(v) => {
                1u8.put(e)?;
                v.put(e)
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        match u8::get(r)? {
            0 => Ok(None),
            1 => Ok(Some(T::get(r)?)),
            _ => Err(Error::Invalid),
        }
    }
    fn heap(&self) -> usize {
        self.as_ref().map_or(0, Wire::heap)
    }
}
impl<A: Wire, B: Wire> Wire for (A, B) {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        self.0.put(e)?;
        self.1.put(e)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        Ok((A::get(r)?, B::get(r)?))
    }
    fn heap(&self) -> usize {
        self.0.heap() + self.1.heap()
    }
}
macro_rules! record {
    ($t:ident{$($field:ident:$ty:ty),*$(,)?})=>{impl Wire for $t{
        fn put(&self,e:&mut Encoder)->Result<()>{$ (self.$field.put(e)?;)* Ok(())}
        fn get(r:&mut Reader<'_>)->Result<Self>{Ok(Self{$($field:<$ty>::get(r)?),*})}
        fn heap(&self)->usize{0$(+self.$field.heap())*}
    }};
}
macro_rules! variants {
    ($t:ident{$($tag:literal=>$variant:ident),*$(,)?})=>{impl Wire for $t{
        fn put(&self,e:&mut Encoder)->Result<()>{let tag:u8=match self{$(Self::$variant=>$tag),*};tag.put(e)}
        fn get(r:&mut Reader<'_>)->Result<Self>{match u8::get(r)?{$($tag=>Ok(Self::$variant),)*_=>Err(Error::Invalid)}}
    }};
}
impl Wire for Id {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        self.0.put(e)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let id = Self(u32::get(r)?);
        id.validate()?;
        Ok(id)
    }
}
variants!(Axis{0=>Row,1=>Column});
variants!(Property{0=>Content,1=>Value,2=>Visible,3=>Enabled,4=>Minimum,5=>Maximum});
variants!(Transport{0=>Http,1=>WebSocket,2=>Mqtt311,3=>Mqtt5,4=>Tcp,5=>ModbusTcp});
variants!(Method{0=>Get,1=>Post,2=>Put,3=>Patch,4=>Delete});
variants!(ValueType{0=>Any,1=>Boolean,2=>Integer,3=>Decimal,4=>Text,5=>Array,6=>Object});
record!(Page{id:Id,title:Text<48>,root:Id});
record!(Node{id:Id,parent:Option<Id>,placement:Placement,component:Component,label:Text<96>,properties:Vec<(Property,Binding)>,action:Option<Id>});
record!(Provider{id:Id,name:Text<48>});
record!(Connection{id:Id,provider:Id,name:Text<48>,transport:Transport,host:Text<253>,port:u16,tls:bool,allow_cleartext:bool,authentication:Authentication});
record!(Request{id:Id,connection:Id,kind:RequestKind,input:Binding,output:Option<Id>,timeout_ms:u32});
record!(Memory{id:Id,provider:Id,name:Text<48>,kind:ValueType,initial:Value,persistent:bool});
record!(Controller{id:Id,provider:Id,name:Text<48>,steps:Vec<Step>});
record!(Project{id:[u8;32],revision:u64,name:Text<48>,bundle:Text<64>,version:u64,serial:u32,entry:Id,pages:Vec<Page>,nodes:Vec<Node>,providers:Vec<Provider>,connections:Vec<Connection>,requests:Vec<Request>,memories:Vec<Memory>,controllers:Vec<Controller>});
impl Wire for Layout {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        match self {
            Self::Flow { axis, gap, padding } => {
                0u8.put(e)?;
                axis.put(e)?;
                gap.put(e)?;
                padding.put(e)
            }
            Self::Canvas => 1u8.put(e),
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        match u8::get(r)? {
            0 => Ok(Self::Flow {
                axis: Axis::get(r)?,
                gap: u16::get(r)?,
                padding: u16::get(r)?,
            }),
            1 => Ok(Self::Canvas),
            _ => Err(Error::Invalid),
        }
    }
}
impl Wire for Placement {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        match self {
            Self::Root => 0u8.put(e),
            Self::Flow { weight, minimum } => {
                1u8.put(e)?;
                weight.put(e)?;
                minimum.put(e)
            }
            Self::Absolute {
                x,
                y,
                width,
                height,
                layer,
            } => {
                2u8.put(e)?;
                x.put(e)?;
                y.put(e)?;
                width.put(e)?;
                height.put(e)?;
                layer.put(e)
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        match u8::get(r)? {
            0 => Ok(Self::Root),
            1 => Ok(Self::Flow {
                weight: u16::get(r)?,
                minimum: <[u16; 2]>::get(r)?,
            }),
            2 => Ok(Self::Absolute {
                x: u16::get(r)?,
                y: u16::get(r)?,
                width: u16::get(r)?,
                height: u16::get(r)?,
                layer: u16::get(r)?,
            }),
            _ => Err(Error::Invalid),
        }
    }
}
impl Wire for Component {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        let tag = match self {
            Self::Container(v) => {
                0u8.put(e)?;
                return v.put(e);
            }
            Self::Text => 1,
            Self::Button => 2,
            Self::Input => 3,
            Self::Toggle => 4,
            Self::Slider => 5,
            Self::Image => 6,
            Self::Gauge => 7,
            Self::Chart => 8,
            Self::List => 9,
            Self::Table => 10,
        };
        (tag as u8).put(e)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        Ok(match u8::get(r)? {
            0 => Self::Container(Layout::get(r)?),
            1 => Self::Text,
            2 => Self::Button,
            3 => Self::Input,
            4 => Self::Toggle,
            5 => Self::Slider,
            6 => Self::Image,
            7 => Self::Gauge,
            8 => Self::Chart,
            9 => Self::List,
            10 => Self::Table,
            _ => return Err(Error::Invalid),
        })
    }
}
impl Wire for Binding {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        match self {
            Self::Constant(v) => {
                0u8.put(e)?;
                v.put(e)
            }
            Self::Source { memory, path } => {
                1u8.put(e)?;
                memory.put(e)?;
                path.put(e)
            }
            Self::Formula(v) => {
                2u8.put(e)?;
                v.put(e)
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        match u8::get(r)? {
            0 => Ok(Self::Constant(Value::get(r)?)),
            1 => Ok(Self::Source {
                memory: Id::get(r)?,
                path: Vec::get(r)?,
            }),
            2 => Ok(Self::Formula(String::get(r)?)),
            _ => Err(Error::Invalid),
        }
    }
    fn heap(&self) -> usize {
        match self {
            Self::Constant(v) => v.bytes() - core::mem::size_of::<Value>(),
            Self::Source { path, .. } => path.heap(),
            Self::Formula(s) => s.heap(),
        }
    }
}
impl Wire for Authentication {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        let (tag, slot) = match self {
            Self::None => return 0u8.put(e),
            Self::Bearer(v) => (1, *v),
            Self::Basic(v) => (2, *v),
            Self::ClientCertificate(v) => (3, *v),
        };
        (tag as u8).put(e)?;
        slot.put(e)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        match u8::get(r)? {
            0 => Ok(Self::None),
            1 => Ok(Self::Bearer(u16::get(r)?)),
            2 => Ok(Self::Basic(u16::get(r)?)),
            3 => Ok(Self::ClientCertificate(u16::get(r)?)),
            _ => Err(Error::Invalid),
        }
    }
}
impl Wire for Framing {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        match self {
            Self::Delimited(v) => {
                0u8.put(e)?;
                v.put(e)
            }
            Self::Fixed(v) => {
                1u8.put(e)?;
                v.put(e)
            }
            Self::LengthPrefixed {
                bytes,
                little_endian,
            } => {
                2u8.put(e)?;
                bytes.put(e)?;
                little_endian.put(e)
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        match u8::get(r)? {
            0 => Ok(Self::Delimited(u8::get(r)?)),
            1 => Ok(Self::Fixed(u16::get(r)?)),
            2 => Ok(Self::LengthPrefixed {
                bytes: u8::get(r)?,
                little_endian: bool::get(r)?,
            }),
            _ => Err(Error::Invalid),
        }
    }
}
impl Wire for RequestKind {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        match self {
            Self::Http { method, path } => {
                0u8.put(e)?;
                method.put(e)?;
                path.put(e)
            }
            Self::WebSocket { path, subscribe } => {
                1u8.put(e)?;
                path.put(e)?;
                subscribe.put(e)
            }
            Self::Mqtt {
                topic,
                qos,
                subscribe,
                retain,
            } => {
                2u8.put(e)?;
                topic.put(e)?;
                qos.put(e)?;
                subscribe.put(e)?;
                retain.put(e)
            }
            Self::Tcp { framing } => {
                3u8.put(e)?;
                framing.put(e)
            }
            Self::Modbus {
                unit,
                function,
                address,
                count,
            } => {
                4u8.put(e)?;
                unit.put(e)?;
                function.put(e)?;
                address.put(e)?;
                count.put(e)
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        match u8::get(r)? {
            0 => Ok(Self::Http {
                method: Method::get(r)?,
                path: Text::get(r)?,
            }),
            1 => Ok(Self::WebSocket {
                path: Text::get(r)?,
                subscribe: bool::get(r)?,
            }),
            2 => Ok(Self::Mqtt {
                topic: Text::get(r)?,
                qos: u8::get(r)?,
                subscribe: bool::get(r)?,
                retain: bool::get(r)?,
            }),
            3 => Ok(Self::Tcp {
                framing: Framing::get(r)?,
            }),
            4 => Ok(Self::Modbus {
                unit: u8::get(r)?,
                function: u8::get(r)?,
                address: u16::get(r)?,
                count: u16::get(r)?,
            }),
            _ => Err(Error::Invalid),
        }
    }
}
impl Wire for Value {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        match self {
            Self::Null => 0u8.put(e),
            Self::Boolean(v) => {
                1u8.put(e)?;
                v.put(e)
            }
            Self::Integer(v) => {
                2u8.put(e)?;
                v.put(e)
            }
            Self::Decimal(v) => {
                3u8.put(e)?;
                v.put(e)
            }
            Self::Text(v) => {
                4u8.put(e)?;
                v.put(e)
            }
            Self::Array(v) => {
                5u8.put(e)?;
                v.put(e)
            }
            Self::Object(v) => {
                6u8.put(e)?;
                v.put(e)
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        match u8::get(r)? {
            0 => Ok(Self::Null),
            1 => Ok(Self::Boolean(bool::get(r)?)),
            2 => Ok(Self::Integer(i64::get(r)?)),
            3 => Ok(Self::Decimal(i64::get(r)?)),
            4 => Ok(Self::Text(String::get(r)?)),
            5 => Ok(Self::Array(Vec::get(r)?)),
            6 => Ok(Self::Object(Vec::get(r)?)),
            _ => Err(Error::Invalid),
        }
    }
    fn heap(&self) -> usize {
        self.bytes() - core::mem::size_of::<Self>()
    }
}
impl Wire for Step {
    fn put(&self, e: &mut Encoder) -> Result<()> {
        match self {
            Self::Set { memory, value } => {
                0u8.put(e)?;
                memory.put(e)?;
                value.put(e)
            }
            Self::Request(v) => {
                1u8.put(e)?;
                v.put(e)
            }
            Self::Call(v) => {
                2u8.put(e)?;
                v.put(e)
            }
            Self::Navigate(v) => {
                3u8.put(e)?;
                v.put(e)
            }
            Self::Notify { title, body } => {
                4u8.put(e)?;
                title.put(e)?;
                body.put(e)
            }
            Self::Delay(v) => {
                5u8.put(e)?;
                v.put(e)
            }
            Self::Condition {
                value,
                when_true,
                when_false,
            } => {
                6u8.put(e)?;
                value.put(e)?;
                when_true.put(e)?;
                when_false.put(e)
            }
            Self::Parallel(v) => {
                7u8.put(e)?;
                v.put(e)
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        match u8::get(r)? {
            0 => Ok(Self::Set {
                memory: Id::get(r)?,
                value: Binding::get(r)?,
            }),
            1 => Ok(Self::Request(Id::get(r)?)),
            2 => Ok(Self::Call(Id::get(r)?)),
            3 => Ok(Self::Navigate(Id::get(r)?)),
            4 => Ok(Self::Notify {
                title: Text::get(r)?,
                body: Binding::get(r)?,
            }),
            5 => Ok(Self::Delay(u32::get(r)?)),
            6 => Ok(Self::Condition {
                value: Binding::get(r)?,
                when_true: Vec::get(r)?,
                when_false: Vec::get(r)?,
            }),
            7 => Ok(Self::Parallel(Vec::get(r)?)),
            _ => Err(Error::Invalid),
        }
    }
    fn heap(&self) -> usize {
        match self {
            Self::Set { value, .. } => value.heap(),
            Self::Notify { body, .. } => body.heap(),
            Self::Condition {
                value,
                when_true,
                when_false,
            } => value.heap() + when_true.heap() + when_false.heap(),
            Self::Parallel(v) => v.heap(),
            _ => 0,
        }
    }
}
