//! Two-slot security association rollover. A new set is staged before the
//! protected REGISTER; only the matching server mutual proof can activate it.
//! The previous set is receive-only for a bounded drain interval. This is IMS
//! access reauthentication, not an IKE exchange or an ePDG tunnel.
use super::{Access, Received, Role};
use crate::{
    Error,
    digest::{MutualProof, Ticket},
};
use core::net::IpAddr;
use subtle::ConstantTimeEq;
use zeroize::Zeroize;

pub const MAX_DRAIN_MS: u64 = 32_000;
pub struct AccessSet {
    slots: [Option<Access>; 2],
    active: Option<usize>,
    pending: Option<usize>,
    retiring: Option<(usize, u64)>,
    generation: u64,
    now: u64,
    last_exchange: u64,
}
impl AccessSet {
    pub fn new(generation: u64, now: u64) -> Result<Self, Error> {
        if generation == 0 {
            return Err(Error::Stale);
        }
        Ok(Self {
            slots: [None, None],
            active: None,
            pending: None,
            retiring: None,
            generation,
            now,
            last_exchange: 0,
        })
    }
    fn advance(&mut self, generation: u64, now: u64) -> Result<(), Error> {
        if generation != self.generation || self.generation == 0 {
            return Err(Error::Stale);
        }
        if now < self.now {
            self.revoke();
            return Err(Error::ClockRollback);
        }
        self.now = now;
        if let Some((slot, end)) = self.retiring
            && now >= end
        {
            self.slots[slot] = None;
            self.retiring = None;
        }
        for slot in 0..2 {
            if self.slots[slot]
                .as_ref()
                .is_some_and(|a| now >= a.agreement.expires)
            {
                self.slots[slot] = None;
                if self.active == Some(slot) {
                    self.active = None;
                }
                if self.pending == Some(slot) {
                    self.pending = None;
                }
                if self.retiring.is_some_and(|(i, _)| i == slot) {
                    self.retiring = None;
                }
            }
        }
        Ok(())
    }
    pub fn poll(&mut self, generation: u64, now: u64) -> Result<(), Error> {
        self.advance(generation, now)
    }
    pub fn deadline(&self) -> Option<u64> {
        self.slots
            .iter()
            .flatten()
            .map(|a| a.agreement.expires)
            .chain(self.retiring.map(|(_, end)| end))
            .min()
    }
    /// Consumes newly derived SAs. Reused tickets and overlapping SPI values
    /// are rejected before any active association can be displaced.
    pub fn stage(&mut self, mut access: Access, now: u64) -> Result<Ticket, Error> {
        self.advance(access.agreement.generation, now)?;
        access.check(self.generation, now)?;
        let ticket = access.agreement.ticket.ok_or(Error::Missing)?;
        if ticket.exchange() <= self.last_exchange {
            return Err(Error::Replay);
        }
        if self.pending.is_some() || self.retiring.is_some() {
            return Err(Error::Capacity);
        }
        let new_spi = spis(&access)?;
        for old in self.slots.iter().flatten() {
            if bool::from(old.nonce_context.ct_eq(&*access.nonce_context)) {
                return Err(Error::Replay);
            }
            let old_spi = spis(old)?;
            if new_spi.iter().any(|spi| old_spi.contains(spi)) {
                return Err(Error::Duplicate);
            }
        }
        let index = self
            .slots
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        self.slots[index] = Some(access);
        self.pending = Some(index);
        self.last_exchange = ticket.exchange();
        Ok(ticket)
    }
    /// Only for the protected authentication exchange. A staged association is
    /// not a registered service; callers must not admit calls from its presence.
    pub fn pending_mut(&mut self, generation: u64, now: u64) -> Result<&mut Access, Error> {
        self.advance(generation, now)?;
        self.slots[self.pending.ok_or(Error::Missing)?]
            .as_mut()
            .ok_or(Error::Expired)
    }
    pub fn active_mut(&mut self, generation: u64, now: u64) -> Result<&mut Access, Error> {
        self.advance(generation, now)?;
        self.slots[self.active.ok_or(Error::Missing)?]
            .as_mut()
            .ok_or(Error::Expired)
    }
    pub fn active_expiry(&self) -> Option<u64> {
        Some(self.slots[self.active?].as_ref()?.agreement.expires)
    }
    pub fn active_ticket(&self) -> Option<Ticket> {
        self.slots[self.active?].as_ref()?.agreement.ticket
    }
    pub fn activate(&mut self, proof: MutualProof, now: u64, drain_ms: u64) -> Result<(), Error> {
        self.advance(proof.generation(), now)?;
        if drain_ms > MAX_DRAIN_MS {
            return Err(Error::Capacity);
        }
        let end = now.checked_add(drain_ms).ok_or(Error::Exhausted)?;
        let next = self.pending.ok_or(Error::Missing)?;
        let ticket = self.slots[next]
            .as_ref()
            .and_then(|a| a.agreement.ticket)
            .ok_or(Error::Missing)?;
        if proof.exchange() != ticket.exchange() {
            return Err(Error::Stale);
        }
        if let Some(old) = self.active {
            if drain_ms == 0 {
                self.slots[old] = None;
            } else {
                self.retiring = Some((old, end));
            }
        }
        self.active = Some(next);
        self.pending = None;
        Ok(())
    }
    pub fn cancel_pending(&mut self) {
        if let Some(index) = self.pending.take() {
            self.slots[index] = None;
        }
    }
    /// SPI selects one set before authentication; failures never try another
    /// key set. Both current and draining receive windows remain independent.
    pub fn open<'a>(
        &mut self,
        generation: u64,
        now: u64,
        source: IpAddr,
        destination: IpAddr,
        packet: &[u8],
        scratch: &'a mut [u8],
    ) -> Result<Received<'a>, Error> {
        scratch.zeroize();
        self.advance(generation, now)?;
        let spi = u32::from_be_bytes(
            packet
                .get(..4)
                .ok_or(Error::Incomplete)?
                .try_into()
                .map_err(|_| Error::Incomplete)?,
        );
        let slot = self
            .slots
            .iter()
            .position(|a| {
                a.as_ref().is_some_and(|a| {
                    a.agreement.local.spi_client == spi || a.agreement.local.spi_server == spi
                })
            })
            .ok_or(Error::Authentication)?;
        self.slots[slot].as_mut().ok_or(Error::Missing)?.open(
            generation,
            now,
            source,
            destination,
            packet,
            scratch,
        )
    }
    pub fn seal(
        &mut self,
        role: Role,
        generation: u64,
        now: u64,
        protocol: u8,
        payload: &[u8],
        out: &mut [u8],
    ) -> Result<usize, Error> {
        self.active_mut(generation, now)?
            .seal(role, generation, now, protocol, payload, out)
    }
    pub fn revoke(&mut self) {
        self.slots = [None, None];
        self.active = None;
        self.pending = None;
        self.retiring = None;
        self.generation = 0;
    }
}
impl Drop for AccessSet {
    fn drop(&mut self) {
        self.revoke();
    }
}
fn spis(a: &Access) -> Result<[u32; 4], Error> {
    let remote = a.agreement.remote.ok_or(Error::Missing)?;
    Ok([
        a.agreement.local.spi_client,
        a.agreement.local.spi_server,
        remote.spi_client,
        remote.spi_server,
    ])
}

impl AccessSet {
    /// Select an installed active/candidate SA by the complete transport tuple.
    /// A draining old set is deliberately never selected for transmission.
    #[allow(clippy::too_many_arguments)]
    pub fn seal_packet(
        &mut self,
        generation: u64,
        now: u64,
        source: IpAddr,
        destination: IpAddr,
        protocol: u8,
        payload: &[u8],
        output: &mut [u8],
    ) -> Result<usize, Error> {
        output.zeroize();
        self.advance(generation, now)?;
        if !matches!(protocol, 6 | 17) || payload.len() < 4 {
            return Err(Error::Unsupported);
        }
        let sport = u16::from_be_bytes([payload[0], payload[1]]);
        let dport = u16::from_be_bytes([payload[2], payload[3]]);
        for index in [self.pending, self.active].into_iter().flatten() {
            let access = self.slots[index].as_mut().ok_or(Error::Expired)?;
            for role in [Role::Client, Role::Server] {
                let route = access.route(role);
                if route.source == source
                    && route.destination == destination
                    && route.source_port == sport
                    && route.destination_port == dport
                {
                    return access.seal(role, generation, now, protocol, payload, output);
                }
            }
        }
        Err(Error::Authentication)
    }
}
