//! Small owned labels, never field values or executable search expressions.
//! One packed word set per widget; no allocation, dictionary or retained index.
use crate::search::normalized;

pub const CAPACITY: usize = 4;
pub const MAX_WORD_BYTES: usize = 24;
pub const MAX_BYTES: usize = 32;
pub const COMPLETIONS: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Duplicate,
    Capacity,
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Tags([u8; MAX_BYTES]);
impl core::fmt::Debug for Tags {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Tags").field("count", &self.len()).finish()
    }
}
impl Default for Tags {
    fn default() -> Self {
        Self::EMPTY
    }
}
impl Tags {
    pub const EMPTY: Self = Self([0; MAX_BYTES]);
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.0
            .split(|b| *b == 0)
            .take_while(|s| !s.is_empty())
            .map(|s| core::str::from_utf8(s).expect("validated widget tag"))
    }
    pub fn is_empty(&self) -> bool {
        self.0[0] == 0
    }
    pub fn len(&self) -> usize {
        self.iter().count()
    }
    pub fn word(&self, index: usize) -> Option<&str> {
        self.iter().nth(index)
    }
    pub fn contains(&self, word: &str) -> bool {
        self.iter().any(|v| equal(v, word))
    }
    pub fn add(&mut self, word: &str) -> Result<(), Error> {
        let word = word.trim().strip_prefix('#').unwrap_or(word.trim());
        if word.is_empty()
            || word.len() > MAX_WORD_BYTES
            || !word
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Err(Error::Invalid);
        }
        if self.contains(word) {
            return Err(Error::Duplicate);
        }
        let used = self.encoded().len();
        if self.len() >= CAPACITY || used + word.len() + 1 > MAX_BYTES {
            return Err(Error::Capacity);
        }
        self.0[used..used + word.len()].copy_from_slice(word.as_bytes());
        Ok(())
    }
    pub fn remove(&mut self, index: usize) -> bool {
        let mut output = Self::EMPTY;
        let mut removed = false;
        for (i, word) in self.iter().enumerate() {
            if i == index {
                removed = true;
            } else {
                output.add(word).expect("subset fits");
            }
        }
        if removed {
            *self = output;
        }
        removed
    }
    pub fn encoded(&self) -> &[u8] {
        let len = self.0.iter().rposition(|b| *b != 0).map_or(0, |i| i + 2);
        &self.0[..len]
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_BYTES || (!bytes.is_empty() && bytes.last() != Some(&0)) {
            return Err(Error::Invalid);
        }
        let mut tags = Self::EMPTY;
        if !bytes.is_empty() {
            for word in bytes[..bytes.len() - 1].split(|b| *b == 0) {
                tags.add(core::str::from_utf8(word).map_err(|_| Error::Invalid)?)?;
            }
        }
        if tags.encoded() != bytes {
            return Err(Error::Invalid);
        }
        Ok(tags)
    }
    /// AND across completed tags; only the final word may still be a prefix.
    pub fn matches(&self, query: &str) -> bool {
        let (completed, pending) = query_parts(query);
        tokens(completed).all(|word| self.contains(word))
            && (pending.is_empty() || self.iter().any(|word| starts_with(word, pending)))
    }
}
pub fn equal(a: &str, b: &str) -> bool {
    a.chars().map(normalized).eq(b.chars().map(normalized))
}
pub fn starts_with(word: &str, prefix: &str) -> bool {
    let mut word = word.chars().map(normalized);
    prefix
        .chars()
        .map(normalized)
        .all(|c| word.next() == Some(c))
}
pub fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|v| !v.is_empty())
        .map(|v| v.strip_prefix('#').unwrap_or(v))
}
pub fn query_parts(query: &str) -> (&str, &str) {
    let at = query
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace() || *c == ',')
        .map_or(0, |(i, c)| i + c.len_utf8());
    let (completed, pending) = query.split_at(at);
    (completed, pending.strip_prefix('#').unwrap_or(pending))
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Reference {
    pub widget: u8,
    pub word: u8,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Token {
    pub start: usize,
    pub end: usize,
    pub cursor: usize,
}
pub fn token_at(query: &str, cursor: usize) -> Token {
    let cursor = if cursor <= query.len() && query.is_char_boundary(cursor) {
        cursor
    } else {
        query.len()
    };
    let delimiter = |c: char| c.is_whitespace() || c == ',';
    let start = query[..cursor]
        .char_indices()
        .rev()
        .find(|(_, c)| delimiter(*c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let end = query[cursor..]
        .char_indices()
        .find(|(_, c)| delimiter(*c))
        .map_or(query.len(), |(i, _)| cursor + i);
    Token { start, end, cursor }
}
/// Stable references into the board, deduplicated and bounded to four choices.
pub fn complete(
    items: &[Option<super::Widget>; super::CAPACITY],
    query: &str,
    selected: Option<&Tags>,
) -> [Option<Reference>; COMPLETIONS] {
    complete_at(items, query, query.len(), selected)
}
pub fn complete_at(
    items: &[Option<super::Widget>; super::CAPACITY],
    query: &str,
    cursor: usize,
    selected: Option<&Tags>,
) -> [Option<Reference>; COMPLETIONS] {
    let mut out = [None; COMPLETIONS];
    let token = token_at(query, cursor);
    let prefix = &query[token.start..token.cursor];
    let pending = prefix.strip_prefix('#').unwrap_or(prefix);
    let completed = || tokens(&query[..token.start]).chain(tokens(&query[token.end..]));
    let mut count = 0;
    for (slot, widget) in items.iter().enumerate() {
        let Some(widget) = widget else { continue };
        if selected.is_none() && !completed().all(|word| widget.tags.contains(word)) {
            continue;
        }
        for (index, word) in widget.tags.iter().enumerate() {
            if !starts_with(word, pending)
                || completed().any(|v| equal(v, word))
                || selected.is_some_and(|s| {
                    let mut candidate = *s;
                    candidate.add(word).is_err()
                })
                || out[..count].iter().flatten().any(|r: &Reference| {
                    items[usize::from(r.widget)]
                        .as_ref()
                        .and_then(|w| w.tags.word(usize::from(r.word)))
                        .is_some_and(|v| equal(v, word))
                })
            {
                continue;
            }
            out[count] = Some(Reference {
                widget: slot as u8,
                word: index as u8,
            });
            count += 1;
            if count == COMPLETIONS {
                return out;
            }
        }
    }
    out
}
