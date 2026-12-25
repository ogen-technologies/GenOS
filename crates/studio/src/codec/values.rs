//! Canonical persistent-memory snapshots, using the project's existing Value
//! codec. No credential slot or runtime service state is part of this format.
use super::{Encoder, OWNED_LIMIT, Reader, Wire};
use crate::{DOCUMENT_BYTES, Error, Id, MEMORY_LIMIT, Project, Result, Value, codec};
use alloc::vec::Vec;
use zeroize::{Zeroize, Zeroizing};
const MAGIC: &[u8; 8] = b"OGSV\0\x01\0\0";
struct PrivateEncoder(Encoder);
impl Drop for PrivateEncoder {
    fn drop(&mut self) {
        self.0.0.zeroize();
    }
}
fn validate(project: &Project, values: &[(Id, Value)], complete: bool) -> Result<usize> {
    if values.len() > MEMORY_LIMIT {
        return Err(Error::Capacity);
    }
    if complete && values.len() != project.memories.iter().filter(|m| m.persistent).count() {
        return Err(Error::Invalid);
    }
    let mut owned = codec::owned_bytes(project)
        .checked_add(core::mem::size_of_val(values))
        .ok_or(Error::Capacity)?;
    for (i, (id, value)) in values.iter().enumerate() {
        id.validate()?;
        if values[..i].iter().any(|(previous, _)| previous == id) {
            return Err(Error::Duplicate(*id));
        }
        let memory = project
            .memories
            .iter()
            .find(|m| m.id == *id && m.persistent)
            .ok_or(Error::Missing(*id))?;
        if !memory.kind.accepts(value) {
            return Err(Error::Type);
        }
        value.validate()?;
        owned = owned
            .checked_add(value.bytes() - core::mem::size_of::<Value>())
            .ok_or(Error::Capacity)?;
        if owned > OWNED_LIMIT {
            return Err(Error::Capacity);
        }
    }
    Ok(owned)
}
pub fn encode(project: &Project, values: &[(Id, Value)]) -> Result<Zeroizing<Vec<u8>>> {
    validate(project, values, true)?;
    let mut e = PrivateEncoder(Encoder(Vec::new()));
    e.0.raw(MAGIC)?;
    project.id.put(&mut e.0)?;
    (values.len() as u16).put(&mut e.0)?;
    // Identifier order is stable even when declarations are rearranged in a
    // later compatible project revision. Only public references are sorted.
    let mut memories: Vec<_> = project.memories.iter().filter(|m| m.persistent).collect();
    memories.sort_unstable_by_key(|m| m.id.0);
    for memory in memories {
        let (_, value) = values
            .iter()
            .find(|(id, _)| *id == memory.id)
            .ok_or(Error::Missing(memory.id))?;
        memory.id.put(&mut e.0)?;
        value.put(&mut e.0)?;
    }
    Ok(Zeroizing::new(core::mem::take(&mut e.0.0)))
}
pub fn decode(project: &Project, bytes: &[u8]) -> Result<Vec<(Id, Value)>> {
    if bytes.len() > DOCUMENT_BYTES
        || bytes.len() < 42
        || !bytes.starts_with(MAGIC)
        || bytes[8..40] != project.id
    {
        return Err(Error::Invalid);
    }
    let mut r = Reader {
        bytes: &bytes[40..],
        used: codec::owned_bytes(project),
        depth: 0,
    };
    let count = usize::from(u16::get(&mut r)?);
    if count > MEMORY_LIMIT {
        return Err(Error::Capacity);
    }
    r.claim(
        count
            .checked_mul(core::mem::size_of::<(Id, Value)>())
            .ok_or(Error::Capacity)?,
    )?;
    let mut values = Vec::new();
    values
        .try_reserve_exact(count)
        .map_err(|_| Error::Capacity)?;
    for _ in 0..count {
        let id = Id::get(&mut r)?;
        if values
            .last()
            .is_some_and(|(previous, _): &(Id, Value)| previous.0 >= id.0)
        {
            return Err(Error::Invalid);
        }
        let value = Value::get(&mut r)?;
        values.push((id, value));
    }
    if !r.bytes.is_empty() {
        return Err(Error::Invalid);
    }
    validate(project, &values, false)?;
    Ok(values)
}

/// Exact length of the existing Value wire format, without allocating or
/// serializing a private temporary. The shape is validated before counting.
pub fn value_encoded_bytes(value: &Value) -> Result<usize> {
    value.validate()?;
    fn count(value: &Value) -> Result<usize> {
        let body = match value {
            Value::Null => 0,
            Value::Boolean(_) => 1,
            Value::Integer(_) | Value::Decimal(_) => 8,
            Value::Text(s) => 4usize.checked_add(s.len()).ok_or(Error::Capacity)?,
            Value::Array(a) => {
                let mut n = 2usize;
                for v in a {
                    n = n.checked_add(count(v)?).ok_or(Error::Capacity)?;
                }
                n
            }
            Value::Object(a) => {
                let mut n = 2usize;
                for (k, v) in a {
                    n = n
                        .checked_add(4 + k.len())
                        .and_then(|n| n.checked_add(count(v).ok()?))
                        .ok_or(Error::Capacity)?;
                }
                n
            }
        };
        body.checked_add(1).ok_or(Error::Capacity)
    }
    count(value)
}
