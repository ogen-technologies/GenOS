//! Declarative automation, never authority. Both shortcuts and assistants must
//! go through the supervisor's review/confirmation protocol for each invocation.
use crate::{AppError, AppId, Text, ValueKind};
#[cfg(feature = "metadata")]
use crate::{Permissions, icons::IconVariants};
#[cfg(feature = "metadata")]
use alloc::vec::Vec;
use zeroize::Zeroize;
mod protocol;
pub use protocol::*;
pub const ACTION_CAPACITY: usize = 8;
pub const PARAMETER_CAPACITY: usize = 3;
/// Shared payload budget, including tags/lengths. Keeps events and native touch
/// queues within their existing size instead of reserving 64 bytes per argument.
pub const ARGUMENT_BYTES: usize = 96;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Parameter {
    pub key: Text<24>,
    pub kind: ValueKind,
    pub required: bool,
}
#[cfg(feature = "metadata")]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Declaration {
    pub id: u16,
    pub key: Text<24>,
    pub title: Text<48>,
    pub parameters: Vec<Parameter>,
    pub permissions: Permissions,
    pub account_required: bool,
    pub assistant_allowed: bool,
    /// ABI 3 actions return this scalar, or no value. ABI 2 has no result channel.
    pub result: Option<ValueKind>,
}
#[cfg(feature = "metadata")]
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Integration {
    pub actions: Vec<Declaration>,
    pub icons: Option<IconVariants>,
    pub vectors: Vec<crate::vector::Declaration>,
}
pub fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
#[cfg(feature = "metadata")]
impl Integration {
    pub fn validate(&self, declared: Permissions) -> Result<(), AppError> {
        if self.actions.len() > ACTION_CAPACITY
            || (self.actions.is_empty() && self.icons.is_none() && self.vectors.is_empty())
        {
            return Err(AppError::Invalid);
        }
        crate::vector::validate(&self.vectors)?;

        for (i, action) in self.actions.iter().enumerate() {
            if action.id == 0
                || !valid_key(action.key.as_str())
                || action.title.is_empty()
                || action.parameters.len() > PARAMETER_CAPACITY
                || action.permissions.bits() & !declared.bits() != 0
                || (action.result.is_some()
                    && !action.permissions.contains(crate::Resource::DataShare))
                || self.actions[..i]
                    .iter()
                    .any(|a| a.id == action.id || a.key == action.key)
            {
                return Err(AppError::Invalid);
            }
            for (p, parameter) in action.parameters.iter().enumerate() {
                if !valid_key(parameter.key.as_str())
                    || action.parameters[..p]
                        .iter()
                        .any(|v| v.key == parameter.key)
                {
                    return Err(AppError::Invalid);
                }
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Value {
    Text(Text<64>),
    Integer(i64),
    Boolean(bool),
}
impl Value {
    pub fn kind(self) -> ValueKind {
        match self {
            Self::Text(_) => ValueKind::Text,
            Self::Integer(_) => ValueKind::Integer,
            Self::Boolean(_) => ValueKind::Boolean,
        }
    }
    pub fn clear(&mut self) {
        match self {
            Self::Text(t) => t.clear(),
            Self::Integer(v) => v.zeroize(),
            Self::Boolean(v) => v.zeroize(),
        }
    }
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Invocation {
    pub action: u16,
    payload: [u8; ARGUMENT_BYTES],
    len: u8,
}
impl core::fmt::Debug for Invocation {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // An error/event log may identify the action, never its private input.
        f.debug_struct("Invocation")
            .field("action", &self.action)
            .finish_non_exhaustive()
    }
}
impl Invocation {
    pub fn new(
        action: u16,
        arguments: [Option<Value>; PARAMETER_CAPACITY],
    ) -> Result<Self, AppError> {
        if action == 0 {
            return Err(AppError::Invalid);
        }
        let bytes: usize = arguments
            .iter()
            .map(|v| match v {
                None => 1,
                Some(Value::Text(t)) => 2 + t.as_str().len(),
                Some(Value::Integer(_)) => 9,
                Some(Value::Boolean(_)) => 2,
            })
            .sum();
        if bytes > ARGUMENT_BYTES {
            return Err(AppError::Capacity);
        }
        let mut result = Self {
            action,
            payload: [0; ARGUMENT_BYTES],
            len: 0,
        };
        let mut append = |bytes: &[u8]| -> Result<(), AppError> {
            let start = usize::from(result.len);
            let end = start + bytes.len();
            result
                .payload
                .get_mut(start..end)
                .ok_or(AppError::Capacity)?
                .copy_from_slice(bytes);
            result.len = end as u8;
            Ok(())
        };
        for value in arguments {
            match value {
                None => append(&[0])?,
                Some(Value::Text(t)) => {
                    append(&[1, t.as_str().len() as u8])?;
                    append(t.as_str().as_bytes())?;
                }
                Some(Value::Integer(v)) => {
                    append(&[2])?;
                    append(&v.to_le_bytes())?;
                }
                Some(Value::Boolean(v)) => append(&[3, u8::from(v)])?,
            }
        }
        Ok(result)
    }
    pub fn argument(&self, index: usize) -> Option<Value> {
        self.arguments().nth(index).flatten()
    }
    pub fn arguments(&self) -> impl ExactSizeIterator<Item = Option<Value>> + '_ {
        let mut rest = self.payload();
        // Payload is private and validated by both constructors.
        (0..PARAMETER_CAPACITY).map(move |_| read_value(&mut rest).ok().flatten())
    }
    pub(crate) fn payload(&self) -> &[u8] {
        &self.payload[..usize::from(self.len)]
    }
    pub(crate) fn from_payload(action: u16, bytes: &[u8]) -> Result<Self, AppError> {
        if action == 0 || bytes.len() > ARGUMENT_BYTES {
            return Err(AppError::Invalid);
        }
        let mut rest = bytes;
        for _ in 0..PARAMETER_CAPACITY {
            read_value(&mut rest)?;
        }
        if !rest.is_empty() {
            return Err(AppError::Invalid);
        }
        let mut result = Self {
            action,
            payload: [0; ARGUMENT_BYTES],
            len: bytes.len() as u8,
        };
        result.payload[..bytes.len()].copy_from_slice(bytes);
        Ok(result)
    }
    #[cfg(feature = "metadata")]
    pub fn validate(&self, schema: &Declaration) -> Result<(), AppError> {
        if self.action != schema.id {
            return Err(AppError::Invalid);
        }
        for (i, value) in self.arguments().enumerate() {
            match (value, schema.parameters.get(i)) {
                (Some(value), Some(p)) if value.kind() == p.kind => {}
                (None, Some(p)) if !p.required => {}
                (None, None) => {}
                _ => return Err(AppError::Invalid),
            }
        }
        Ok(())
    }
    pub fn clear(&mut self) {
        self.payload.zeroize();
        self.len = PARAMETER_CAPACITY as u8;
        self.action = 0;
    }
}
fn take<'a>(rest: &mut &'a [u8], n: usize) -> Result<&'a [u8], AppError> {
    let (value, next) = rest.split_at_checked(n).ok_or(AppError::Invalid)?;
    *rest = next;
    Ok(value)
}
fn read_value(rest: &mut &[u8]) -> Result<Option<Value>, AppError> {
    Ok(match take(rest, 1)?[0] {
        0 => None,
        1 => {
            let n = usize::from(take(rest, 1)?[0]);
            Some(Value::Text(Text::new(
                core::str::from_utf8(take(rest, n)?).map_err(|_| AppError::Invalid)?,
            )?))
        }
        2 => Some(Value::Integer(i64::from_le_bytes(
            take(rest, 8)?.try_into().map_err(|_| AppError::Invalid)?,
        ))),
        3 => Some(Value::Boolean(match take(rest, 1)?[0] {
            0 => false,
            1 => true,
            _ => return Err(AppError::Invalid),
        })),
        _ => return Err(AppError::Invalid),
    })
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub target: AppId,
    pub invocation: Invocation,
}
/// Provenance supplied by trusted composition, never parsed from model output.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    User,
    Shortcut(crate::AppInstanceId),
    Assistant,
}
