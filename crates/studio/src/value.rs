//! Bounded values. Decimal arithmetic is explicit and independent of CPU FP.
use crate::{Error, Result};
use alloc::{string::String, vec::Vec};
use zeroize::Zeroize;

pub const VALUE_BYTES: usize = 64 * 1024;
pub const VALUE_ITEMS: usize = 1024;
pub const VALUE_DEPTH: usize = 16;
pub const NUMBER_SCALE: i64 = 1_000_000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Value {
    Null,
    Boolean(bool),
    Integer(i64),
    /// Millionths; conversion never silently rounds a non-representable value.
    Decimal(i64),
    Text(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}
impl Value {
    pub fn validate(&self) -> Result<()> {
        fn visit(value: &Value, depth: usize, items: &mut usize, bytes: &mut usize) -> Result<()> {
            *items = items.checked_add(1).ok_or(Error::Capacity)?;
            if depth > VALUE_DEPTH || *items > VALUE_ITEMS {
                return Err(Error::Capacity);
            }
            *bytes = bytes
                .checked_add(core::mem::size_of::<Value>())
                .ok_or(Error::Capacity)?;
            match value {
                Value::Text(s) => *bytes = bytes.checked_add(s.len()).ok_or(Error::Capacity)?,
                Value::Array(values) => {
                    for v in values {
                        visit(v, depth + 1, items, bytes)?;
                    }
                }
                Value::Object(values) => {
                    for (i, (key, v)) in values.iter().enumerate() {
                        if key.is_empty()
                            || key.len() > 96
                            || values[..i].iter().any(|(k, _)| k == key)
                        {
                            return Err(Error::Invalid);
                        }
                        *bytes = bytes.checked_add(key.len()).ok_or(Error::Capacity)?;
                        visit(v, depth + 1, items, bytes)?;
                    }
                }
                _ => {}
            }
            if *bytes > VALUE_BYTES {
                return Err(Error::Capacity);
            }
            Ok(())
        }
        visit(self, 0, &mut 0, &mut 0)
    }
    pub fn erase(&mut self) {
        self.wipe();
        *self = Self::Null;
    }
    fn wipe(&mut self) {
        match self {
            Self::Boolean(v) => v.zeroize(),
            Self::Integer(v) | Self::Decimal(v) => v.zeroize(),
            Self::Text(s) => s.zeroize(),
            Self::Array(values) => {
                for v in values.iter_mut() {
                    v.wipe();
                }
                values.clear();
            }
            Self::Object(values) => {
                for (key, v) in values.iter_mut() {
                    key.zeroize();
                    v.wipe();
                }
                values.clear();
            }
            _ => {}
        }
    }
    pub fn number(&self) -> Result<i64> {
        match self {
            Self::Integer(v) => v.checked_mul(NUMBER_SCALE).ok_or(Error::Arithmetic),
            Self::Decimal(v) => Ok(*v),
            _ => Err(Error::Type),
        }
    }
    pub fn bytes(&self) -> usize {
        core::mem::size_of::<Self>()
            + match self {
                Self::Text(s) => s.capacity(),
                Self::Array(v) => {
                    v.capacity() * core::mem::size_of::<Self>()
                        + v.iter()
                            .map(|v| v.bytes() - core::mem::size_of::<Self>())
                            .sum::<usize>()
                }
                Self::Object(v) => {
                    v.capacity() * core::mem::size_of::<(String, Self)>()
                        + v.iter()
                            .map(|(k, v)| k.capacity() + v.bytes() - core::mem::size_of::<Self>())
                            .sum::<usize>()
                }
                _ => 0,
            }
    }
}
impl Drop for Value {
    fn drop(&mut self) {
        self.wipe();
    }
}
