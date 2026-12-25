//! Versioned private record shared by built-in owners and trusted local projections.
use crate::{AppError, Text};

pub const BYTES: usize = 2048;
pub struct Record {
    pub draft: [Text<96>; 2],
    pub contacts: [[Text<96>; 2]; 8],
    pub selected: Option<usize>,
    pub mode: u8,
    /// Persisted before submitting one explicit call/SMS action.
    pub intent: Option<crate::telephony_request::IntentId>,
    pub ids: [u64; 8],
    pub favorites: u8,
    next_id: u64,
}
impl Record {
    pub fn empty() -> Self {
        Self {
            draft: [Text::EMPTY; 2],
            contacts: [[Text::EMPTY; 2]; 8],
            selected: None,
            mode: 0,
            intent: None,
            ids: [0; 8],
            favorites: 0,
            next_id: 1,
        }
    }
    pub fn decode(kind: u8, bytes: &[u8]) -> Result<Self, AppError> {
        let mut model = Self::empty();
        model.decode_into(kind, bytes)?;
        Ok(model)
    }
    /// Reuse the caller-owned record without a second record-sized result.
    /// A failed decode erases both the old record and any partial new fields.
    pub fn decode_into(&mut self, kind: u8, bytes: &[u8]) -> Result<(), AppError> {
        self.erase();
        self.next_id = 1;
        let result = self.decode_fields(kind, bytes);
        if result.is_err() {
            self.erase();
            self.next_id = 1;
        }
        result
    }
    fn decode_fields(&mut self, kind: u8, bytes: &[u8]) -> Result<(), AppError> {
        let n = bytes.len();
        if kind > 5
            || !(7..=BYTES).contains(&n)
            || &bytes[..4] != b"OGBA"
            || !matches!(bytes[4], 1..=4)
            || bytes[5] != kind
        {
            return Err(AppError::Invalid);
        }
        let model = self;
        model.selected = match bytes[6] {
            255 => None,
            0..=7 => Some(bytes[6] as usize),
            _ => return Err(AppError::Invalid),
        };
        let mut at = if bytes[4] >= 2 {
            model.mode = *bytes.get(7).filter(|_| n >= 8).ok_or(AppError::Invalid)?;
            8
        } else {
            7
        };
        for text in model
            .draft
            .iter_mut()
            .chain(model.contacts.iter_mut().flatten())
        {
            let len = *bytes.get(at).filter(|_| at < n).ok_or(AppError::Invalid)? as usize;
            at += 1;
            let end = at
                .checked_add(len)
                .filter(|end| *end <= n)
                .ok_or(AppError::Invalid)?;
            *text =
                Text::new(core::str::from_utf8(&bytes[at..end]).map_err(|_| AppError::Invalid)?)?;
            at = end;
        }
        if bytes[4] == 3 {
            if kind != 4 || n != at + 73 {
                return Err(AppError::Invalid);
            }
            model.next_id = u64::from_le_bytes(
                bytes[at..at + 8]
                    .try_into()
                    .map_err(|_| AppError::Invalid)?,
            );
            at += 8;
            model.favorites = bytes[at];
            at += 1;
            for id in &mut model.ids {
                *id = u64::from_le_bytes(
                    bytes[at..at + 8]
                        .try_into()
                        .map_err(|_| AppError::Invalid)?,
                );
                at += 8;
            }
            for (i, id) in model.ids.iter().enumerate() {
                if (*id == 0) != model.contacts[i][0].is_empty()
                    || (*id == 0 && model.favorites & (1 << i) != 0)
                    || *id >= model.next_id
                    || (*id != 0 && model.ids[..i].contains(id))
                {
                    return Err(AppError::Invalid);
                }
            }
        } else if kind == 4 {
            model.reconcile_ids()?;
        }
        if bytes[4] == 4 {
            if !matches!(kind, 3 | 5) || n != at + 16 {
                return Err(AppError::Invalid);
            }
            let raw: [u8; 16] = bytes[at..at + 16]
                .try_into()
                .map_err(|_| AppError::Invalid)?;
            model.intent = if raw == [0; 16] {
                None
            } else {
                Some(crate::telephony_request::IntentId::from_bytes(raw)?)
            };
            at += 16;
        }
        if at != n {
            return Err(AppError::Invalid);
        }
        // Number strings must remain ASCII: dialer backspace operates on bytes.
        if matches!(kind, 3 | 4) && !number(model.draft[1].as_str()) {
            return Err(AppError::Invalid);
        }
        if kind == 5 && !number(model.draft[0].as_str()) {
            return Err(AppError::Invalid);
        }
        if kind == 4 {
            if model.contacts.iter().any(|c| !number(c[1].as_str())) {
                return Err(AppError::Invalid);
            }
            if model
                .selected
                .is_some_and(|i| model.contacts[i][0].is_empty())
            {
                return Err(AppError::Invalid);
            }
            if bytes[4] == 1
                && model.draft
                    != model
                        .selected
                        .map_or([Text::EMPTY; 2], |i| model.contacts[i])
            {
                model.mode = 1;
            }
        }
        let max_mode = match kind {
            4 => 2,
            1 => 1,
            _ => 0,
        };
        if model.mode > max_mode || (kind == 4 && model.mode == 2 && model.selected.is_none()) {
            return Err(AppError::Invalid);
        }
        Ok(())
    }
    fn erase(&mut self) {
        self.intent = None;
        self.ids.fill(0);
        self.favorites = 0;
        self.selected = None;
        self.mode = 0;
        self.next_id = 0;
        for text in self
            .draft
            .iter_mut()
            .chain(self.contacts.iter_mut().flatten())
        {
            text.clear();
        }
    }
    fn reconcile_ids(&mut self) -> Result<(), AppError> {
        for i in 0..8 {
            if self.contacts[i][0].is_empty() {
                self.ids[i] = 0;
                self.favorites &= !(1 << i);
            } else if self.ids[i] == 0 {
                self.ids[i] = self.next_id;
                self.next_id = self.next_id.checked_add(1).ok_or(AppError::Capacity)?;
            }
        }
        Ok(())
    }
    pub fn encode(&mut self, kind: u8, bytes: &mut [u8; BYTES]) -> Result<usize, AppError> {
        if kind == 4 {
            self.reconcile_ids()?;
        }
        bytes.fill(0);
        bytes[..5].copy_from_slice(b"OGBA\x02");
        bytes[5] = kind;
        bytes[6] = self.selected.map_or(255, |i| i as u8);
        bytes[7] = self.mode;
        let mut at = 8;
        for text in self.draft.iter().chain(self.contacts.iter().flatten()) {
            let s = text.as_str().as_bytes();
            bytes[at] = s.len() as u8;
            at += 1;
            bytes[at..at + s.len()].copy_from_slice(s);
            at += s.len();
        }
        if kind == 4 {
            bytes[4] = 3;
            bytes[at..at + 8].copy_from_slice(&self.next_id.to_le_bytes());
            at += 8;
            bytes[at] = self.favorites;
            at += 1;
            for id in self.ids {
                bytes[at..at + 8].copy_from_slice(&id.to_le_bytes());
                at += 8;
            }
        }
        if matches!(kind, 3 | 5) {
            bytes[4] = 4;
            bytes[at..at + 16].copy_from_slice(&self.intent.map_or([0; 16], |id| id.to_bytes()));
            at += 16;
        }
        Ok(at)
    }
}

fn number(s: &str) -> bool {
    s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_digit() || b"+*# ()-".contains(&b))
}
impl Drop for Record {
    fn drop(&mut self) {
        self.erase();
    }
}
