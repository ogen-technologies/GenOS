//! Read-only selected-file MTP/PTP engine. No paths, directory enumeration or
//! writable object operations cross this boundary. USB controller/class-control
//! binding belongs to the BSP; see `Transport` for stream termination semantics.
//!
//! Field order and operation codes follow USB-IF MTP 1.1's standard operations
//! and the primary AOSP interoperability implementation (no source imported):
//! https://www.usb.org/document-library/media-transfer-protocol-v11-spec-and-mtp-v11-adopters-agreement
//! https://android.googlesource.com/platform/frameworks/av/+/refs/heads/main/media/mtp/MtpServer.cpp
use crate::{
    Failure, MAX_OPERATION_US,
    wire::mtp::{Header, Kind, MAX_SELECTED_OBJECTS, ObjectHandle, Session},
};
use zeroize::Zeroize;

pub const CHUNK_BYTES: usize = 4096;
pub const COMMAND_BYTES: usize = 32;
pub const MAX_POLL_STEPS: usize = 16;
pub const STORAGE_ID: u32 = 0x0001_0001;
pub const FORMAT_UNDEFINED: u16 = 0x3000;
pub const MAX_OBJECT_BYTES: u32 = u32::MAX - 12;
const OPS: [u16; 10] = [
    0x1001, 0x1002, 0x1003, 0x1004, 0x1005, 0x1006, 0x1007, 0x1008, 0x1009, 0x101b,
];

/// Stable selection authority supplied by the trusted unlocked file picker.
/// Host session/transaction numbers can never create one of these grants.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Selection {
    pub unlock_epoch: u64,
    pub grant: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Capability {
    pub object: u64,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ControlRequest {
    pub request_type: u8,
    pub request: u8,
    pub value: u16,
    pub interface: u16,
    pub length: u16,
}

/// Cached, sanitized export metadata. The backend must use an immutable object
/// revision while the capability is live; a file mutation invalidates its grant.
pub struct Metadata {
    name: [u8; 192],
    name_len: u8,
    bytes: u32,
}
impl Metadata {
    pub fn new(name: &str, bytes: u32) -> Result<Self, Failure> {
        if name.is_empty()
            || name.len() > 192
            || matches!(name, "." | "..")
            || name
                .chars()
                .any(|c| c.is_control() || matches!(c, '/' | '\\'))
            || bytes > MAX_OBJECT_BYTES
        {
            return Err(Failure::Invalid);
        }
        let mut result = Self {
            name: [0; 192],
            name_len: name.len() as u8,
            bytes,
        };
        result.name[..name.len()].copy_from_slice(name.as_bytes());
        Ok(result)
    }
    fn name(&self) -> Result<&str, Failure> {
        core::str::from_utf8(&self.name[..usize::from(self.name_len)]).map_err(|_| Failure::Invalid)
    }
    pub fn byte_len(&self) -> u32 {
        self.bytes
    }
}
impl Drop for Metadata {
    fn drop(&mut self) {
        self.name.zeroize();
        self.name_len.zeroize();
        self.bytes.zeroize();
    }
}

/// Nonblocking owner of already selected file capabilities. `metadata` reads
/// cached bounded values only. `read` fills the complete slice on true; false
/// means asynchronous data is not ready, with no cursor advancement. Implementors
/// must check selection + exact object revision before accessing private data.
pub trait SelectedFiles {
    fn valid(&self, selection: Selection) -> bool;
    fn permits(&self, selection: Selection, object: Capability) -> bool;
    fn metadata(&mut self, selection: Selection, object: Capability) -> Result<Metadata, Failure>;
    fn read(
        &mut self,
        selection: Selection,
        object: Capability,
        offset: u32,
        out: &mut [u8],
    ) -> Result<bool, Failure>;
    /// Retire this transfer owner's grant and erase its private staging state.
    fn revoke(&mut self, selection: Selection);
}

/// Already admitted MTP USB endpoints, including class cancellation/reset.
/// `receive` yields bounded stream bytes, possibly fragmented command headers.
/// A successful transmit consumes all bytes; false consumes none. Non-final
/// chunks must not cause USB short-packet termination. `end` closes the container
/// with the required short packet/ZLP. `cancel` synchronously fences queued bytes
/// for the transaction and resets endpoint framing; it must not wait on the host.
pub trait Transport {
    fn receive(&mut self, out: &mut [u8]) -> Result<Option<usize>, Failure>;
    fn transmit(&mut self, bytes: &[u8], end: bool) -> Result<bool, Failure>;
    fn cancel(&mut self, transaction: u32) -> Result<(), Failure>;
    /// Fence transfers and restore the class endpoints to their initial state.
    fn reset(&mut self) -> Result<(), Failure>;
    fn stop(&mut self);
}

#[derive(Clone, Copy)]
struct Reply {
    transaction: u32,
    code: u16,
    parameter: Option<u32>,
    finish: bool,
    close: bool,
}
#[derive(Clone, Copy)]
struct Transfer {
    object: Capability,
    offset: u32,
    remaining: u32,
    total: u32,
    header: Header,
    first: bool,
}

pub struct Server<T: Transport, F: SelectedFiles> {
    transport: T,
    files: F,
    selection: Selection,
    objects: [Option<Capability>; MAX_SELECTED_OBJECTS],
    session: Session,
    receive: [u8; 512],
    receive_len: usize,
    receive_at: usize,
    command: [u8; COMMAND_BYTES],
    command_len: usize,
    output: [u8; CHUNK_BYTES],
    output_len: usize,
    output_end: bool,
    output_response: bool,
    reply: Option<Reply>,
    transfer: Option<Transfer>,
    output_object: Option<Capability>,
    deadline: Option<u64>,
    timeout: u64,
    last_now: u64,
    active: bool,
}
impl<T: Transport, F: SelectedFiles> Server<T, F> {
    pub fn new(
        mut transport: T,
        mut files: F,
        selection: Selection,
        selected: &[Capability],
        timeout_us: u64,
    ) -> Result<Self, Failure> {
        let valid = selection.unlock_epoch != 0
            && selection.grant != 0
            && selected.len() <= MAX_SELECTED_OBJECTS
            && timeout_us > 0
            && timeout_us <= MAX_OPERATION_US
            && files.valid(selection)
            && selected.iter().enumerate().all(|(i, c)| {
                c.object != 0
                    && c.revision != 0
                    && selected[..i].iter().all(|p| p.object != c.object)
                    && files.permits(selection, *c)
            });
        if !valid {
            transport.stop();
            files.revoke(selection);
            return Err(Failure::Denied);
        }
        let mut objects = [None; MAX_SELECTED_OBJECTS];
        for (slot, value) in objects.iter_mut().zip(selected) {
            *slot = Some(*value);
        }
        Ok(Self {
            transport,
            files,
            selection,
            objects,
            session: Session::new(),
            receive: [0; 512],
            receive_len: 0,
            receive_at: 0,
            command: [0; COMMAND_BYTES],
            command_len: 0,
            output: [0; CHUNK_BYTES],
            output_len: 0,
            output_end: false,
            output_response: false,
            reply: None,
            transfer: None,
            output_object: None,
            deadline: None,
            timeout: timeout_us,
            last_now: 0,
            active: true,
        })
    }
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn busy(&self) -> bool {
        self.reply.is_some() || self.command_len != 0 || self.buffered_commands()
    }
    /// Commands already copied from USB must not wait for another endpoint IRQ.
    /// After consuming a full poll budget the supervisor also schedules another
    /// turn; a shorter poll that yields for I/O waits for readiness or deadline.
    pub fn buffered_commands(&self) -> bool {
        self.receive_at < self.receive_len
    }
    pub fn next_deadline_us(&self) -> Option<u64> {
        self.deadline
    }
    fn authority_live(&self) -> bool {
        self.files.valid(self.selection)
            && self
                .objects
                .iter()
                .flatten()
                .all(|o| self.files.permits(self.selection, *o))
    }
    pub fn stop(&mut self) {
        if self.active {
            self.transport.stop();
            self.files.revoke(self.selection);
        }
        self.active = false;
        self.session.close();
        self.clear_buffers();
        for object in self.objects.iter_mut().flatten() {
            object.object.zeroize();
            object.revision.zeroize();
        }
        self.objects.fill(None);
        self.selection.unlock_epoch.zeroize();
        self.selection.grant.zeroize();
    }
    fn clear_buffers(&mut self) {
        self.receive.zeroize();
        self.command.zeroize();
        self.output.zeroize();
        self.receive_len = 0;
        self.receive_at = 0;
        self.command_len = 0;
        self.output_len = 0;
        self.reply = None;
        if let Some(transfer) = &mut self.transfer {
            transfer.object.object.zeroize();
            transfer.object.revision.zeroize();
            transfer.offset.zeroize();
            transfer.remaining.zeroize();
            transfer.total.zeroize();
        }
        self.transfer = None;
        if let Some(object) = &mut self.output_object {
            object.object.zeroize();
            object.revision.zeroize();
        }
        self.output_object = None;
        self.deadline = None;
        self.output_response = false;
    }
    /// Called from the class CancelRequest handler with its validated transaction.
    /// No bulk response is appended to an interrupted data container.
    pub fn cancel(&mut self, transaction: u32) -> Result<(), Failure> {
        let reply = if let Some(reply) = self.reply {
            if reply.transaction != transaction {
                return Err(Failure::Stale);
            }
            Some(reply)
        } else {
            if self.command_len == 0 {
                return Err(Failure::Stale);
            }
            if self.command_len >= 12
                && Header::decode(&self.command[..self.command_len], COMMAND_BYTES as u32)?
                    .transaction
                    != transaction
            {
                return Err(Failure::Stale);
            }
            None
        };
        if let Err(error) = self.transport.cancel(transaction) {
            self.stop();
            return Err(error);
        }
        if reply.is_some_and(|r| r.finish) {
            self.session
                .finish(self.selection.unlock_epoch, transaction)?;
        } else if reply.is_none() && self.session.id().is_some() {
            // A replay may itself be cancelled; clearing framing still succeeds,
            // but never moves the transaction counter backwards.
            let _ = self
                .session
                .discard_transaction(self.selection.unlock_epoch, transaction);
        }
        self.clear_buffers();
        Ok(())
    }
    /// USB Still Image class requests. The BSP supplies its descriptor's exact
    /// interface and stalls EP0 on errors. No extended events exist. Host cancel
    /// is synchronous, so its completed status is OK, not device-initiated STALL.
    pub fn control(
        &mut self,
        interface: u8,
        request: ControlRequest,
        data: &[u8],
        output: &mut [u8],
    ) -> Result<usize, Failure> {
        if !self.active {
            return Err(Failure::Unavailable);
        }
        if !self.authority_live() {
            self.stop();
            return Err(Failure::Denied);
        }
        if request.value != 0 || request.interface != u16::from(interface) {
            return Err(Failure::Invalid);
        }
        match (request.request_type, request.request) {
            (0x21, 0x64) if request.length == 6 && data.len() == 6 => {
                if data[..2] != [1, 0x40] {
                    return Err(Failure::Invalid);
                }
                self.cancel(u32::from_le_bytes(
                    data[2..].try_into().map_err(|_| Failure::Invalid)?,
                ))?;
                Ok(0)
            }
            (0x21, 0x66) if request.length == 0 && data.is_empty() => {
                if let Err(error) = self.transport.reset() {
                    self.stop();
                    return Err(error);
                }
                self.session.close();
                self.clear_buffers();
                Ok(0)
            }
            (0xa1, 0x67) if data.is_empty() => {
                let length = 4;
                if usize::from(request.length) < length || output.len() < length {
                    return Err(Failure::Capacity);
                }
                let code: u16 = if self.busy() { 0x2019 } else { 0x2001 };
                output[..2].copy_from_slice(&(length as u16).to_le_bytes());
                output[2..4].copy_from_slice(&code.to_le_bytes());
                Ok(length)
            }
            _ => Err(Failure::Unsupported),
        }
    }
    /// At most 16 bounded state-machine steps; false readiness yields immediately.
    /// Any revocation, framing error or transport failure fences endpoints and
    /// erases staged bytes before returning an error.
    pub fn poll(&mut self, now_us: u64, budget: usize) -> Result<usize, Failure> {
        if !self.active {
            return Err(Failure::Unavailable);
        }
        if now_us < self.last_now || !self.authority_live() {
            self.stop();
            return Err(Failure::Denied);
        }
        self.last_now = now_us;
        if self.deadline.is_some_and(|d| now_us >= d) {
            // Local expiry cannot pretend to be a host cancellation. Retire the
            // admitted transport; re-entry requires a fresh owner/admission.
            self.stop();
            return Err(Failure::Timeout);
        }
        let mut steps = 0;
        for _ in 0..budget.min(MAX_POLL_STEPS) {
            match self.step(now_us) {
                Ok(true) => steps += 1,
                Ok(false) => break,
                Err(error) => {
                    self.stop();
                    return Err(error);
                }
            }
        }
        Ok(steps)
    }
    fn step(&mut self, now: u64) -> Result<bool, Failure> {
        if !self.authority_live() {
            return Err(Failure::Denied);
        }
        if self.output_len != 0 {
            if self
                .output_object
                .is_some_and(|o| !self.files.permits(self.selection, o))
            {
                return Err(Failure::Denied);
            }
            if !self
                .transport
                .transmit(&self.output[..self.output_len], self.output_end)?
            {
                return Ok(false);
            }
            self.output[..self.output_len].zeroize();
            self.output_len = 0;
            if self.output_response {
                let reply = self.reply.take().ok_or(Failure::Invalid)?;
                if reply.finish {
                    self.session
                        .finish(self.selection.unlock_epoch, reply.transaction)?;
                }
                if reply.close {
                    self.session.close();
                }
                self.output_response = false;
                self.output_object = None;
                self.deadline = if self.buffered_commands() {
                    Some(now.checked_add(self.timeout).ok_or(Failure::Invalid)?)
                } else {
                    None
                };
            }
            return Ok(true);
        }
        if self.transfer.is_some() {
            return self.prepare_chunk();
        }
        if let Some(reply) = self.reply {
            Header {
                length: if reply.parameter.is_some() { 16 } else { 12 },
                kind: Kind::Response,
                code: reply.code,
                transaction: reply.transaction,
            }
            .encode(&mut self.output)?;
            if let Some(p) = reply.parameter {
                self.output[12..16].copy_from_slice(&p.to_le_bytes());
            }
            self.output_len = if reply.parameter.is_some() { 16 } else { 12 };
            self.output_end = true;
            self.output_response = true;
            return Ok(true);
        }
        if self.receive_at == self.receive_len {
            self.receive.zeroize();
            self.receive_at = 0;
            self.receive_len = 0;
            self.receive_len = match self.transport.receive(&mut self.receive)? {
                Some(0) | None => return Ok(false),
                Some(n) if n <= 512 => n,
                _ => return Err(Failure::Invalid),
            };
        }
        while self.receive_at < self.receive_len {
            if self.command_len == COMMAND_BYTES {
                return Err(Failure::Invalid);
            }
            self.command[self.command_len] = self.receive[self.receive_at];
            self.receive[self.receive_at] = 0;
            self.command_len += 1;
            self.receive_at += 1;
            if self.command_len == 1 {
                self.deadline = Some(now.checked_add(self.timeout).ok_or(Failure::Invalid)?);
            }
            if self.command_len >= 12 {
                let header =
                    Header::decode(&self.command[..self.command_len], COMMAND_BYTES as u32)?;
                if header.kind != Kind::Command {
                    return Err(Failure::Invalid);
                }
                if self.command_len == header.length as usize {
                    let mut parameters = [0u32; 5];
                    let count = (self.command_len - 12) / 4;
                    for (slot, bytes) in parameters
                        .iter_mut()
                        .zip(self.command[12..self.command_len].chunks_exact(4))
                    {
                        *slot = u32::from_le_bytes(bytes.try_into().map_err(|_| Failure::Invalid)?);
                    }
                    self.command.zeroize();
                    self.command_len = 0;
                    self.dispatch(header, &parameters[..count])?;
                    return Ok(true);
                }
            }
        }
        Ok(true)
    }
    fn object(&self, handle: u32) -> Result<Capability, u16> {
        let object = handle
            .checked_sub(1)
            .and_then(|i| self.objects.get(i as usize))
            .copied()
            .flatten()
            .ok_or(0x2009u16)?;
        if !self
            .session
            .permits(self.selection.unlock_epoch, ObjectHandle(handle))
            || !self.files.permits(self.selection, object)
        {
            return Err(0x2009);
        }
        Ok(object)
    }
    fn dispatch(&mut self, header: Header, p: &[u32]) -> Result<(), Failure> {
        let mut reply = Reply {
            transaction: header.transaction,
            code: 0x2001,
            parameter: None,
            finish: false,
            close: false,
        };
        if header.code == 0x1002 {
            if p.len() != 1 || p[0] == 0 || header.transaction != 0 {
                reply.code = 0x201d;
            } else if let Some(id) = self.session.id() {
                reply.code = 0x201e;
                reply.parameter = Some(id);
            } else {
                self.session.open(p[0], self.selection.unlock_epoch)?;
                for (i, object) in self.objects.iter().enumerate() {
                    if object.is_some_and(|o| self.files.permits(self.selection, o)) {
                        self.session
                            .select(self.selection.unlock_epoch, ObjectHandle(i as u32 + 1))?;
                    }
                }
            }
            self.reply = Some(reply);
            return Ok(());
        }
        if self.session.id().is_none() {
            if header.code != 0x1001 {
                reply.code = 0x2003;
                self.reply = Some(reply);
                return Ok(());
            }
            if header.transaction != 0 {
                reply.code = 0x2004;
                self.reply = Some(reply);
                return Ok(());
            }
        } else if self
            .session
            .begin(self.selection.unlock_epoch, header)
            .is_err()
        {
            reply.code = 0x2004;
            self.reply = Some(reply);
            return Ok(());
        } else {
            reply.finish = true;
        }
        self.reply = Some(reply);
        let result = self.operation(header, p);
        if let Err(code) = result {
            self.output.zeroize();
            self.output_len = 0;
            self.transfer = None;
            self.output_object = None;
            self.reply.as_mut().ok_or(Failure::Invalid)?.code = code;
        }
        Ok(())
    }
    fn operation(&mut self, header: Header, p: &[u32]) -> Result<(), u16> {
        match header.code {
            0x1001 if p.is_empty() => self.device_info(header),
            0x1003 if p.is_empty() => {
                self.reply.as_mut().ok_or(0x2002u16)?.close = true;
                Ok(())
            }
            0x1004 if p.is_empty() => {
                let mut w = Writer::new(&mut self.output[12..]);
                w.u32(1)?;
                w.u32(STORAGE_ID)?;
                let len = w.len;
                self.data(header, len)
            }
            0x1005 if p.len() == 1 => self.storage_info(header, p[0]),
            0x1006 | 0x1007 if p.len() == 3 => self.handles(header, p),
            0x1008 if p.len() == 1 => self.object_info(header, p[0]),
            0x1009 if p.len() == 1 => self.get_object(header, p[0], 0, None),
            0x101b if p.len() == 3 => self.get_object(header, p[0], p[1], Some(p[2])),
            code if OPS.contains(&code) => Err(0x201d),
            // Explicitly read-only, including vendor writes: no provider call.
            _ => Err(0x2005),
        }
    }
    fn data(&mut self, mut header: Header, len: usize) -> Result<(), u16> {
        header.kind = Kind::Data;
        header.length = (12 + len) as u32;
        header.encode(&mut self.output).map_err(|_| 0x2002u16)?;
        self.output_len = 12 + len;
        self.output_end = true;
        Ok(())
    }
    fn device_info(&mut self, header: Header) -> Result<(), u16> {
        let mut w = Writer::new(&mut self.output[12..]);
        w.u16(100)?;
        w.u32(6)?;
        w.u16(100)?;
        w.string("")?;
        w.u16(0)?;
        w.u32(OPS.len() as u32)?;
        for code in OPS {
            w.u16(code)?;
        }
        for _ in 0..3 {
            w.u32(0)?;
        } // no events, device properties or capture formats
        w.u32(1)?;
        w.u16(FORMAT_UNDEFINED)?;
        for text in ["OGEN", "Selected files", "1.0", ""] {
            w.string(text)?;
        }
        let len = w.len;
        self.data(header, len)
    }
    fn storage_info(&mut self, header: Header, storage: u32) -> Result<(), u16> {
        if storage != STORAGE_ID {
            return Err(0x2008);
        }
        let mut total = 0u64;
        for capability in self.objects.iter().flatten() {
            if self.files.permits(self.selection, *capability) {
                total += u64::from(
                    self.files
                        .metadata(self.selection, *capability)
                        .map_err(map_file_error)?
                        .bytes,
                );
            }
        }
        let mut w = Writer::new(&mut self.output[12..]);
        w.u16(1)?;
        w.u16(1)?;
        w.u16(1)?; // fixed ROM, flat, read-only without deletion
        w.u64(total)?;
        w.u64(0)?;
        w.u32(0)?;
        w.string("Selected files")?;
        w.string("")?;
        let len = w.len;
        self.data(header, len)
    }
    fn handles(&mut self, header: Header, p: &[u32]) -> Result<(), u16> {
        if !matches!(p[0], STORAGE_ID | u32::MAX) {
            return Err(0x2008);
        }
        if p[1] != 0 && p[1] != u32::from(FORMAT_UNDEFINED) {
            return Err(0x2014);
        }
        if !matches!(p[2], 0 | u32::MAX) {
            return Err(0x2009);
        }
        let mut handles = [0u32; MAX_SELECTED_OBJECTS];
        let mut count = 0;
        for i in 0..self.objects.len() {
            if self.object(i as u32 + 1).is_ok() {
                handles[count] = i as u32 + 1;
                count += 1;
            }
        }
        if header.code == 0x1006 {
            self.reply.as_mut().ok_or(0x2002u16)?.parameter = Some(count as u32);
            return Ok(());
        }
        let mut w = Writer::new(&mut self.output[12..]);
        w.u32(count as u32)?;
        for h in &handles[..count] {
            w.u32(*h)?;
        }
        let len = w.len;
        handles.zeroize();
        self.data(header, len)
    }
    fn object_info(&mut self, header: Header, handle: u32) -> Result<(), u16> {
        let object = self.object(handle)?;
        let metadata = self
            .files
            .metadata(self.selection, object)
            .map_err(map_file_error)?;
        self.output_object = Some(object);
        let mut w = Writer::new(&mut self.output[12..]);
        w.u32(STORAGE_ID)?;
        w.u16(FORMAT_UNDEFINED)?;
        w.u16(1)?;
        w.u32(metadata.bytes)?;
        w.u16(0)?;
        for _ in 0..7 {
            w.u32(0)?;
        } // no thumbnail/dimensions/parent
        w.u16(0)?;
        w.u32(0)?;
        w.u32(0)?; // no association or sequence
        w.string(metadata.name().map_err(map_file_error)?)?;
        for _ in 0..3 {
            w.string("")?;
        } // no source dates/keywords/path disclosure
        let len = w.len;
        self.data(header, len)
    }
    fn get_object(
        &mut self,
        header: Header,
        handle: u32,
        offset: u32,
        length: Option<u32>,
    ) -> Result<(), u16> {
        let object = self.object(handle)?;
        let metadata = self
            .files
            .metadata(self.selection, object)
            .map_err(map_file_error)?;
        let remaining = metadata.bytes.checked_sub(offset).ok_or(0x201du16)?;
        let total = length.map_or(remaining, |n| n.min(remaining));
        if total > MAX_OBJECT_BYTES {
            return Err(0x201d);
        }
        if length.is_some() {
            self.reply.as_mut().ok_or(0x2002u16)?.parameter = Some(total);
        }
        self.output_object = Some(object);
        self.transfer = Some(Transfer {
            object,
            offset,
            remaining: total,
            total,
            header,
            first: true,
        });
        Ok(())
    }
    fn prepare_chunk(&mut self) -> Result<bool, Failure> {
        let mut transfer = self.transfer.ok_or(Failure::Invalid)?;
        if !self.files.permits(self.selection, transfer.object) {
            return Err(Failure::Denied);
        }
        let prefix = if transfer.first { 12 } else { 0 };
        let size = (transfer.remaining as usize).min(CHUNK_BYTES - prefix);
        if size != 0
            && !self.files.read(
                self.selection,
                transfer.object,
                transfer.offset,
                &mut self.output[prefix..prefix + size],
            )?
        {
            self.output.zeroize();
            return Ok(false);
        }
        if !self.authority_live() {
            return Err(Failure::Denied);
        }
        if transfer.first {
            Header {
                length: 12 + transfer.total,
                kind: Kind::Data,
                ..transfer.header
            }
            .encode(&mut self.output)?;
        }
        transfer.first = false;
        transfer.offset = transfer
            .offset
            .checked_add(size as u32)
            .ok_or(Failure::Invalid)?;
        transfer.remaining -= size as u32;
        self.output_len = prefix + size;
        self.output_end = transfer.remaining == 0;
        self.transfer = if transfer.remaining == 0 {
            None
        } else {
            Some(transfer)
        };
        Ok(true)
    }
}
impl<T: Transport, F: SelectedFiles> Drop for Server<T, F> {
    fn drop(&mut self) {
        self.stop();
    }
}
fn map_file_error(error: Failure) -> u16 {
    match error {
        Failure::Denied | Failure::Stale => 0x200f,
        Failure::Busy => 0x2019,
        _ => 0x2002,
    }
}
struct Writer<'a> {
    out: &'a mut [u8],
    len: usize,
}
impl<'a> Writer<'a> {
    fn new(out: &'a mut [u8]) -> Self {
        Self { out, len: 0 }
    }
    fn bytes(&mut self, b: &[u8]) -> Result<(), u16> {
        let end = self.len.checked_add(b.len()).ok_or(0x2002u16)?;
        self.out
            .get_mut(self.len..end)
            .ok_or(0x2002u16)?
            .copy_from_slice(b);
        self.len = end;
        Ok(())
    }
    fn u16(&mut self, v: u16) -> Result<(), u16> {
        self.bytes(&v.to_le_bytes())
    }
    fn u32(&mut self, v: u32) -> Result<(), u16> {
        self.bytes(&v.to_le_bytes())
    }
    fn u64(&mut self, v: u64) -> Result<(), u16> {
        self.bytes(&v.to_le_bytes())
    }
    fn string(&mut self, s: &str) -> Result<(), u16> {
        if s.is_empty() {
            return self.bytes(&[0]);
        }
        let units = s.encode_utf16().count();
        if units > 254 || s.contains('\0') {
            return Err(0x2002);
        }
        self.bytes(&[(units + 1) as u8])?;
        for unit in s.encode_utf16() {
            self.u16(unit)?;
        }
        self.u16(0)
    }
}
