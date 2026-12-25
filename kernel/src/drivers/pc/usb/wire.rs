//! xHCI1.2 sections5/6: checked register/ring arithmetic and TRB wire values.
//! The controller module alone performs volatile publication and ownership.
pub const TRBS: usize = 256;
pub const TRB_BYTES: usize = 16;
pub const SLOTS: usize = 16;
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
pub struct Trb {
    pub parameter: u64,
    pub status: u32,
    pub control: u32,
}
const _: () = assert!(core::mem::size_of::<Trb>() == TRB_BYTES);
impl Trb {
    pub const fn new(parameter: u64, status: u32, control: u32) -> Self {
        Self {
            parameter,
            status,
            control,
        }
    }
    pub const fn kind(self) -> u8 {
        ((self.control >> 10) & 63) as u8
    }
    pub const fn slot(self) -> u8 {
        (self.control >> 24) as u8
    }
    pub const fn endpoint(self) -> u8 {
        ((self.control >> 16) & 31) as u8
    }
    pub const fn completion(self) -> u8 {
        (self.status >> 24) as u8
    }
    pub const fn residual(self) -> usize {
        (self.status & 0xffffff) as usize
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Cursor {
    pub next: usize,
    pub cycle: bool,
}
impl Default for Cursor {
    fn default() -> Self {
        Self::new()
    }
}
impl Cursor {
    pub const fn new() -> Self {
        Self {
            next: 0,
            cycle: true,
        }
    }
    /// The producer always reserves the final TRB for the single segment Link.
    pub fn producer_advance(&mut self) -> bool {
        self.next += 1;
        if self.next == TRBS - 1 {
            self.next = 0;
            self.cycle = !self.cycle;
            true
        } else {
            false
        }
    }
    pub fn consumer_advance(&mut self) {
        self.next += 1;
        if self.next == TRBS {
            self.next = 0;
            self.cycle = !self.cycle
        }
    }
}
#[derive(Clone, Copy)]
pub struct Arena {
    start: usize,
    end: usize,
    next: usize,
}
impl Arena {
    pub fn new(start: usize, bytes: usize) -> Option<Self> {
        if start == 0 || !start.is_multiple_of(4096) || bytes == 0 || !bytes.is_multiple_of(4096) {
            return None;
        }
        Some(Self {
            start,
            end: start.checked_add(bytes)?,
            next: start,
        })
    }
    pub fn take(&mut self, bytes: usize, align: usize) -> Option<usize> {
        if bytes == 0 || !align.is_power_of_two() || align < 64 {
            return None;
        }
        let p = self.next.checked_add(align - 1)? & !(align - 1);
        let end = p.checked_add(bytes)?;
        if p < self.start || end > self.end {
            return None;
        }
        self.next = end;
        Some(p)
    }
}
pub fn dma_range(start: usize, end: usize, address: usize, bytes: usize) -> bool {
    start != 0
        && start < end
        && address >= start
        && address.checked_add(bytes).is_some_and(|last| last <= end)
}
pub fn transfer_span(start: usize, end: usize, address: usize, bytes: usize) -> bool {
    bytes <= 16384 && dma_range(start, end, address, bytes) && (address & 0xffff) + bytes <= 65536
}
pub const fn port_neutral(portsc: u32) -> u32 {
    portsc & ((1 << 9) | (3 << 14) | (7 << 25))
}
pub const fn scratchpads(hcs2: u32) -> usize {
    (((hcs2 >> 21) & 31) << 5 | ((hcs2 >> 27) & 31)) as usize
}
/// Transfers submitted without EventData must report an exact pointer-backed
/// success. A short control payload is never accepted as a complete descriptor.
pub const fn exact_completion(event: Trb, requested: usize) -> bool {
    event.kind() == 32
        && event.control & 4 == 0
        && (event.completion() == 1 || requested != 0 && event.completion() == 13)
        && event.residual() == 0
        && requested <= 16384
}
pub fn setup(request_type: u8, request: u8, value: u16, index: u16, length: u16) -> Trb {
    let packet = u64::from_le_bytes([
        request_type,
        request,
        value as u8,
        (value >> 8) as u8,
        index as u8,
        (index >> 8) as u8,
        length as u8,
        (length >> 8) as u8,
    ]);
    let transfer = if length == 0 {
        0
    } else if request_type & 128 != 0 {
        3
    } else {
        2
    };
    Trb::new(packet, 8, (2 << 10) | (1 << 6) | (transfer << 16))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn producer_and_event_cycles_differ() {
        let mut c = Cursor::new();
        for _ in 0..254 {
            assert!(!c.producer_advance())
        }
        assert!(c.producer_advance());
        assert_eq!(c.next, 0);
        assert!(!c.cycle);
        let mut e = Cursor::new();
        for _ in 0..255 {
            e.consumer_advance()
        }
        assert_eq!(e.next, 255);
        e.consumer_advance();
        assert_eq!(e.next, 0);
        assert!(!e.cycle);
    }
    #[test]
    fn dma_never_overflows_or_crosses_transfer_boundary() {
        let start = 0x1000_0000;
        let end = start + 16 * 1024 * 1024;
        let mut a = Arena::new(start, end - start).unwrap();
        let p = a.take(4096, 4096).unwrap();
        assert_eq!(p, start);
        assert!(!transfer_span(start, end, p + 65530, 32));
        assert!(!dma_range(start, end, usize::MAX - 2, 8));
        assert!(a.take(usize::MAX, 64).is_none());
        assert!(a.take(0, 4096).is_none());
        assert!(a.take(1, 96).is_none());
        let p = a.take(16384, 65536).unwrap();
        assert_eq!(p % 65536, 0);
        assert!(transfer_span(start, end, p, 16384));
        assert!(Arena::new(usize::MAX - 4095, 4096).is_none());
    }
    #[test]
    fn reset_never_acknowledges_change_or_disables_enabled_port() {
        assert_eq!(port_neutral(u32::MAX), 0x0e00c200);
        assert_eq!(port_neutral((1 << 1) | (1 << 17)), 0);
    }
    #[test]
    fn scratchpad_and_setup_fields() {
        assert_eq!(scratchpads((2 << 21) | (3 << 27)), 67);
        let t = setup(128, 6, 0x100, 0, 18);
        assert_eq!(t.parameter, 0x0012000001000680);
        assert_eq!(t.kind(), 2);
        assert_eq!((t.control >> 16) & 3, 3);
    }
    #[test]
    fn short_or_failed_control_phases_are_not_exact() {
        let full = Trb::new(0, 1 << 24, 32 << 10);
        assert!(exact_completion(full, 18));
        assert!(!exact_completion(
            Trb {
                status: (13 << 24) | 1,
                ..full
            },
            18
        ));
        assert!(exact_completion(
            Trb {
                status: 13 << 24,
                ..full
            },
            18
        ));
        assert!(!exact_completion(
            Trb {
                status: 13 << 24,
                ..full
            },
            0
        ));
        assert!(!exact_completion(
            Trb {
                status: 6 << 24,
                ..full
            },
            18
        ));
        assert!(!exact_completion(
            Trb {
                control: full.control | 4,
                ..full
            },
            18
        ));
        assert!(!exact_completion(
            Trb {
                status: (1 << 24) | 1,
                ..full
            },
            0
        ));
    }
}
