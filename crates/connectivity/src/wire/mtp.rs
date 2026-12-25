//! MTP USB container framing and session/transaction admission. Object access
//! belongs to a selected-file service; no raw paths or volume IDs are accepted.
use crate::Failure;
use zeroize::Zeroize;
pub const HEADER_BYTES: usize = 12;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum Kind {
    Command = 1,
    Data = 2,
    Response = 3,
    Event = 4,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Header {
    pub length: u32,
    pub kind: Kind,
    pub code: u16,
    pub transaction: u32,
}
impl Header {
    pub fn decode(bytes: &[u8], max_container: u32) -> Result<Self, Failure> {
        if bytes.len() < HEADER_BYTES {
            return Err(Failure::Invalid);
        }
        let length = u32::from_le_bytes(bytes[..4].try_into().map_err(|_| Failure::Invalid)?);
        let kind = match u16::from_le_bytes([bytes[4], bytes[5]]) {
            1 => Kind::Command,
            2 => Kind::Data,
            3 => Kind::Response,
            4 => Kind::Event,
            _ => return Err(Failure::Invalid),
        };
        if length < HEADER_BYTES as u32
            || length > max_container
            || kind != Kind::Data
                && (length > 32 || !(length - HEADER_BYTES as u32).is_multiple_of(4))
        {
            return Err(Failure::Invalid);
        }
        let code = u16::from_le_bytes([bytes[6], bytes[7]]);
        let expected = match kind {
            Kind::Command | Kind::Data => 0x1000,
            Kind::Response => 0x2000,
            Kind::Event => 0x4000,
        };
        // Standard and vendor extension namespaces are both permitted.
        if code & 0xf000 != expected && code & 0xf000 != expected + 0x8000 {
            return Err(Failure::Invalid);
        }
        Ok(Self {
            length,
            kind,
            code,
            transaction: u32::from_le_bytes(bytes[8..12].try_into().map_err(|_| Failure::Invalid)?),
        })
    }
    pub fn encode(self, output: &mut [u8]) -> Result<(), Failure> {
        if output.len() < HEADER_BYTES {
            return Err(Failure::Capacity);
        }
        let mut header = [0; HEADER_BYTES];
        header[..4].copy_from_slice(&self.length.to_le_bytes());
        header[4..6].copy_from_slice(&(self.kind as u16).to_le_bytes());
        header[6..8].copy_from_slice(&self.code.to_le_bytes());
        header[8..12].copy_from_slice(&self.transaction.to_le_bytes());
        Self::decode(&header, u32::MAX)?;
        output[..HEADER_BYTES].copy_from_slice(&header);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ObjectHandle(pub u32);
pub const MAX_SELECTED_OBJECTS: usize = 64;
pub struct Session {
    session: Option<u32>,
    generation: u64,
    last_transaction: u32,
    active: Option<(u32, u16)>,
    selected: [Option<ObjectHandle>; MAX_SELECTED_OBJECTS],
}
impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}
impl Session {
    pub fn id(&self) -> Option<u32> {
        self.session
    }
    pub const fn new() -> Self {
        Self {
            session: None,
            generation: 0,
            last_transaction: 0,
            active: None,
            selected: [None; MAX_SELECTED_OBJECTS],
        }
    }
    pub fn open(&mut self, session: u32, generation: u64) -> Result<(), Failure> {
        if session == 0 || generation == 0 {
            return Err(Failure::Invalid);
        }
        if self.session.is_some() {
            return Err(Failure::Busy);
        }
        self.session = Some(session);
        self.generation = generation;
        self.last_transaction = 0;
        Ok(())
    }
    pub fn select(&mut self, generation: u64, object: ObjectHandle) -> Result<(), Failure> {
        self.check(generation)?;
        if object.0 == 0 || object.0 == u32::MAX {
            return Err(Failure::Invalid);
        }
        if self.selected.contains(&Some(object)) {
            return Ok(());
        }
        *self
            .selected
            .iter_mut()
            .find(|p| p.is_none())
            .ok_or(Failure::Capacity)? = Some(object);
        Ok(())
    }
    pub fn objects(&self) -> impl Iterator<Item = ObjectHandle> + '_ {
        self.selected.iter().copied().flatten()
    }
    pub fn permits(&self, generation: u64, object: ObjectHandle) -> bool {
        self.check(generation).is_ok() && self.selected.contains(&Some(object))
    }
    pub fn begin(&mut self, generation: u64, header: Header) -> Result<(), Failure> {
        self.check(generation)?;
        header.encode(&mut [0; HEADER_BYTES])?;
        if self.active.is_some() {
            return Err(Failure::Busy);
        }
        if header.kind != Kind::Command
            || header.transaction == 0
            || header.transaction <= self.last_transaction
        {
            return Err(Failure::Invalid);
        }
        self.last_transaction = header.transaction;
        self.active = Some((header.transaction, header.code));
        Ok(())
    }
    /// A host cancellation may arrive before the entire command container.
    /// Record its identity without admitting or executing an operation.
    pub fn discard_transaction(
        &mut self,
        generation: u64,
        transaction: u32,
    ) -> Result<(), Failure> {
        self.check(generation)?;
        if self.active.is_some() {
            return Err(Failure::Busy);
        }
        if transaction == 0 || transaction <= self.last_transaction {
            return Err(Failure::Invalid);
        }
        self.last_transaction = transaction;
        Ok(())
    }
    pub fn accept_data(&self, generation: u64, header: Header) -> Result<(), Failure> {
        self.check(generation)?;
        if header.kind != Kind::Data || self.active != Some((header.transaction, header.code)) {
            return Err(Failure::Stale);
        }
        Ok(())
    }
    pub fn finish(&mut self, generation: u64, transaction: u32) -> Result<(), Failure> {
        self.check(generation)?;
        if self.active.is_none_or(|a| a.0 != transaction) {
            return Err(Failure::Stale);
        }
        self.active = None;
        Ok(())
    }
    pub fn close(&mut self) {
        self.session = None;
        self.active = None;
        for object in self.selected.iter_mut().flatten() {
            object.0.zeroize();
        }
        self.selected.fill(None);
        self.generation = 0;
        self.last_transaction = 0;
    }
    fn check(&self, generation: u64) -> Result<(), Failure> {
        if self.session.is_none() || generation == 0 || generation != self.generation {
            Err(Failure::Denied)
        } else {
            Ok(())
        }
    }
}
