//! Flattened Devicetree v17 reader with strict bounds and balanced nodes.
use crate::{Error, be32};

pub const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_DEPTH: usize = 32;

#[derive(Clone, Copy)]
pub struct Fdt<'a> {
    structure: &'a [u8],
    strings: &'a [u8],
}

fn word(bytes: &[u8], offset: usize) -> Result<u32, Error> {
    be32(bytes.get(offset..offset + 4).ok_or(Error::Truncated)?)
}

fn cstr(bytes: &[u8], start: usize) -> Result<(&str, usize), Error> {
    let tail = bytes.get(start..).ok_or(Error::Truncated)?;
    let length = tail.iter().position(|&v| v == 0).ok_or(Error::Truncated)?;
    if length > 255 {
        return Err(Error::Limit);
    }
    let text = core::str::from_utf8(&tail[..length]).map_err(|_| Error::Invalid)?;
    Ok((text, start + length + 1))
}

impl<'a> Fdt<'a> {
    pub fn size(header: &[u8]) -> Result<usize, Error> {
        if word(header, 0)? != 0xd00d_feed {
            return Err(Error::Invalid);
        }
        let size = word(header, 4)? as usize;
        if !(40..=MAX_BYTES).contains(&size) {
            return Err(Error::Limit);
        }
        Ok(size)
    }

    pub fn new(bytes: &'a [u8]) -> Result<Self, Error> {
        let total = Self::size(bytes)?;
        let bytes = bytes.get(..total).ok_or(Error::Truncated)?;
        if word(bytes, 20)? != 17 || word(bytes, 24)? > 17 {
            return Err(Error::Invalid);
        }
        let structure = word(bytes, 8)? as usize;
        let strings = word(bytes, 12)? as usize;
        let reservations = word(bytes, 16)? as usize;
        let strings_size = word(bytes, 32)? as usize;
        let structure_size = word(bytes, 36)? as usize;
        let structure_end = structure.checked_add(structure_size).ok_or(Error::Limit)?;
        let strings_end = strings.checked_add(strings_size).ok_or(Error::Limit)?;
        if structure < 40
            || strings < 40
            || reservations < 40
            || !structure.is_multiple_of(4)
            || !reservations.is_multiple_of(8)
            || structure_end > total
            || strings_end > total
            || structure < strings_end && strings < structure_end
        {
            return Err(Error::Invalid);
        }
        let mut cursor = reservations;
        for _ in 0..=256 {
            let entry = bytes.get(cursor..cursor + 16).ok_or(Error::Truncated)?;
            cursor += 16;
            if reservations < structure_end && structure < cursor
                || reservations < strings_end && strings < cursor
            {
                return Err(Error::Conflict);
            }
            if entry.iter().all(|&v| v == 0) {
                let tree = Self {
                    structure: &bytes[structure..structure_end],
                    strings: &bytes[strings..strings_end],
                };
                tree.scan(None)?;
                return Ok(tree);
            }
        }
        Err(Error::Limit)
    }

    pub fn property(&self, path: &str, name: &str) -> Result<Option<&'a [u8]>, Error> {
        if !path.starts_with('/') || path.contains("//") {
            return Err(Error::Invalid);
        }
        self.scan(Some((path, name)))
    }

    pub fn required(&self, path: &str, name: &str) -> Result<&'a [u8], Error> {
        self.property(path, name)?.ok_or(Error::Missing)
    }

    fn scan(&self, query: Option<(&str, &str)>) -> Result<Option<&'a [u8]>, Error> {
        let mut stack = [""; MAX_DEPTH];
        let mut depth = 0;
        let mut cursor = 0;
        let mut root_seen = false;
        let mut found = None;
        while cursor < self.structure.len() {
            let tag = word(self.structure, cursor)?;
            cursor += 4;
            match tag {
                1 => {
                    if depth == MAX_DEPTH || depth == 0 && root_seen {
                        return Err(Error::Limit);
                    }
                    let (name, end) = cstr(self.structure, cursor)?;
                    if depth == 0 && !name.is_empty() || depth != 0 && name.is_empty() {
                        return Err(Error::Invalid);
                    }
                    root_seen = true;
                    stack[depth] = name;
                    depth += 1;
                    cursor = (end + 3) & !3;
                }
                2 => {
                    depth = depth.checked_sub(1).ok_or(Error::Invalid)?;
                }
                3 => {
                    if depth == 0 {
                        return Err(Error::Invalid);
                    }
                    let length = word(self.structure, cursor)? as usize;
                    let offset = word(self.structure, cursor + 4)? as usize;
                    let (name, _) = cstr(self.strings, offset)?;
                    cursor += 8;
                    let end = cursor.checked_add(length).ok_or(Error::Limit)?;
                    let value = self.structure.get(cursor..end).ok_or(Error::Truncated)?;
                    if let Some((path, wanted)) = query
                        && name == wanted
                        && stack[1..depth]
                            .iter()
                            .copied()
                            .eq(path.split('/').filter(|s| !s.is_empty()))
                    {
                        if found.is_some() {
                            return Err(Error::Conflict);
                        }
                        found = Some(value);
                    }
                    cursor = (end + 3) & !3;
                }
                4 => {}
                9 if root_seen && depth == 0 && cursor == self.structure.len() => return Ok(found),
                _ => return Err(Error::Invalid),
            }
        }
        Err(Error::Truncated)
    }
}
