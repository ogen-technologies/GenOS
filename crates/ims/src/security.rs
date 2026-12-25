//! RFC 3329 / TS 33.203 Release 19 security agreement, bounded client profile.
//! Only ESP transport mode AES-GCM-US with a 128-bit IMS key is installable.
//! Legacy shared-salt AES-GCM, NULL protection, AH and tunnels are not fallback.
mod overlap;
pub use overlap::{AccessSet, MAX_DRAIN_MS};

use crate::{
    Error,
    auth::Algorithm,
    digest::{SessionKeys, Ticket},
    sip::Encoder,
};
use core::{fmt::Write, net::IpAddr};
use gen_ipsec::{Configuration, Inbound, Outbound};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use zeroize::{Zeroize, Zeroizing};

pub const MAX_HEADER: usize = 2048;
pub const MAX_OFFERS: usize = 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ports {
    pub client: u16,
    pub server: u16,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Parameters {
    pub spi_client: u32,
    pub spi_server: u32,
    pub ports: Ports,
}
impl Parameters {
    fn validate(self) -> Result<(), Error> {
        if self.spi_client <= 255
            || self.spi_server <= 255
            || self.spi_client == self.spi_server
            || self.ports.client == 0
            || self.ports.server == 0
            || self.ports.client == self.ports.server
        {
            Err(Error::Syntax)
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Protection {
    AesGcmUs,
    Unsupported,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Offer {
    pub protection: Protection,
    pub preference: u16,
    pub parameters: Option<Parameters>,
}

pub struct ServerList<'a> {
    wire: &'a str,
    offers: [Option<Offer>; MAX_OFFERS],
    len: usize,
}
impl<'a> ServerList<'a> {
    pub fn parse(wire: &'a str) -> Result<Self, Error> {
        if wire.is_empty() || wire.len() > MAX_HEADER {
            return Err(Error::Capacity);
        }
        if wire.bytes().any(|b| b < 32 && b != b'\t' || b > 126) {
            return Err(Error::Syntax);
        }
        // Quoted extension values are outside this strict profile; rejecting
        // them avoids treating commas/semicolons inside a quote as separators.
        if wire.contains(['"', '\\']) {
            return Err(Error::Unsupported);
        }
        let mut out = Self {
            wire,
            offers: [None; MAX_OFFERS],
            len: 0,
        };
        let mut same_parameters = None;
        for mechanism in wire.split(',') {
            if out.len == MAX_OFFERS {
                return Err(Error::Capacity);
            }
            let mut parts = mechanism.trim().split(';');
            let name = parts.next().ok_or(Error::Syntax)?.trim();
            if name.is_empty() || !name.bytes().all(crate::sip::token) {
                return Err(Error::Syntax);
            }
            let ipsec = name.eq_ignore_ascii_case("ipsec-3gpp");
            let mut seen: [Option<&str>; 16] = [None; 16];
            let (mut alg, mut ealg, mut mode, mut protocol) = (None, None, None, None);
            let (mut spi_c, mut spi_s, mut port_c, mut port_s, mut q) =
                (None, None, None, None, None);
            for (count, parameter) in parts.enumerate() {
                if count == seen.len() {
                    return Err(Error::Capacity);
                }
                let (name, value) = parameter.trim().split_once('=').ok_or(Error::Syntax)?;
                let (name, value) = (name.trim(), value.trim());
                if name.is_empty()
                    || value.is_empty()
                    || !name.bytes().all(crate::sip::token)
                    || !value.bytes().all(crate::sip::token)
                {
                    return Err(Error::Syntax);
                }
                if seen[..count]
                    .iter()
                    .flatten()
                    .any(|old| old.eq_ignore_ascii_case(name))
                {
                    return Err(Error::Duplicate);
                }
                seen[count] = Some(name);
                if name.eq_ignore_ascii_case("q") {
                    q = Some(preference(value)?);
                } else if name.eq_ignore_ascii_case("alg") {
                    alg = Some(value);
                } else if name.eq_ignore_ascii_case("ealg") {
                    ealg = Some(value);
                } else if name.eq_ignore_ascii_case("mod") {
                    mode = Some(value);
                } else if name.eq_ignore_ascii_case("prot") {
                    protocol = Some(value);
                } else if name.eq_ignore_ascii_case("spi-c") {
                    spi_c = Some(crate::sip::decimal(value)?);
                } else if name.eq_ignore_ascii_case("spi-s") {
                    spi_s = Some(crate::sip::decimal(value)?);
                } else if name.eq_ignore_ascii_case("port-c") {
                    port_c = Some(
                        u16::try_from(crate::sip::decimal(value)?).map_err(|_| Error::Syntax)?,
                    );
                } else if name.eq_ignore_ascii_case("port-s") {
                    port_s = Some(
                        u16::try_from(crate::sip::decimal(value)?).map_err(|_| Error::Syntax)?,
                    );
                }
            }
            let q = q.unwrap_or(1000);
            if out.offers[..out.len]
                .iter()
                .flatten()
                .any(|o| o.preference == q)
            {
                return Err(Error::Duplicate);
            }
            let parameters = if ipsec {
                let parameters = Parameters {
                    spi_client: spi_c.ok_or(Error::Missing)?,
                    spi_server: spi_s.ok_or(Error::Missing)?,
                    ports: Ports {
                        client: port_c.ok_or(Error::Missing)?,
                        server: port_s.ok_or(Error::Missing)?,
                    },
                };
                parameters.validate()?;
                if same_parameters.is_some_and(|old| old != parameters) {
                    return Err(Error::Syntax);
                }
                same_parameters = Some(parameters);
                if alg.is_none() {
                    return Err(Error::Missing);
                }
                Some(parameters)
            } else {
                None
            };
            let protection = if ipsec
                && alg.is_some_and(|v| v.eq_ignore_ascii_case("null"))
                && ealg.is_some_and(|v| v.eq_ignore_ascii_case("aes-gcm-us"))
                && mode.is_none_or(|v| v.eq_ignore_ascii_case("trans"))
                && protocol.is_none_or(|v| v.eq_ignore_ascii_case("esp"))
            {
                Protection::AesGcmUs
            } else {
                Protection::Unsupported
            };
            out.offers[out.len] = Some(Offer {
                protection,
                preference: q,
                parameters,
            });
            out.len += 1;
        }
        Ok(out)
    }
    pub fn offers(&self) -> impl Iterator<Item = &Offer> {
        self.offers[..self.len].iter().flatten()
    }
    pub fn select(&self) -> Result<Offer, Error> {
        self.offers()
            .filter(|o| o.protection == Protection::AesGcmUs && o.preference != 0)
            .max_by_key(|o| o.preference)
            .copied()
            .ok_or(Error::Unsupported)
    }
    pub const fn wire(&self) -> &str {
        self.wire
    }
}
fn preference(value: &str) -> Result<u16, Error> {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if !matches!(whole, "0" | "1")
        || fraction.len() > 3
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(Error::Syntax);
    }
    if whole == "1" {
        if fraction.bytes().any(|b| b != b'0') {
            return Err(Error::Syntax);
        }
        return Ok(1000);
    }
    let mut result = 0;
    let mut multiplier = 100;
    for digit in fraction.bytes() {
        result += (digit - b'0') as u16 * multiplier;
        multiplier /= 10;
    }
    Ok(result)
}

pub struct Agreement {
    local: Parameters,
    remote: Option<Parameters>,
    ticket: Option<Ticket>,
    generation: u64,
    created: u64,
    expires: u64,
    client: [u8; 256],
    client_len: usize,
    server: [u8; MAX_HEADER],
    server_len: usize,
}
impl Agreement {
    pub fn new(local: Parameters, generation: u64, now: u64, expires: u64) -> Result<Self, Error> {
        local.validate()?;
        if generation == 0 {
            return Err(Error::Stale);
        }
        if expires <= now {
            return Err(Error::Expired);
        }
        let mut out = Self {
            local,
            remote: None,
            ticket: None,
            generation,
            created: now,
            expires,
            client: [0; 256],
            client_len: 0,
            server: [0; MAX_HEADER],
            server_len: 0,
        };
        let mut w = Writer {
            bytes: &mut out.client,
            len: 0,
        };
        write!(w,"ipsec-3gpp;alg=null;ealg=aes-gcm-us;prot=esp;mod=trans;spi-c={};spi-s={};port-c={};port-s={}",local.spi_client,local.spi_server,local.ports.client,local.ports.server).map_err(|_|Error::Capacity)?;
        out.client_len = w.len;
        Ok(out)
    }
    pub fn initial_headers(&self, encoder: &mut Encoder<'_>) -> Result<(), Error> {
        encoder.header("Security-Client", self.client())?;
        encoder.header("Require", "sec-agree")?;
        encoder.header("Proxy-Require", "sec-agree")
    }
    pub fn observe_server(
        &mut self,
        generation: u64,
        now: u64,
        ticket: Ticket,
        value: &str,
    ) -> Result<(), Error> {
        self.check(generation, now)?;
        if ticket.generation() != generation {
            return Err(Error::Stale);
        }
        if self.remote.is_some() {
            return Err(Error::Stale);
        }
        let list = ServerList::parse(value)?;
        let remote = list.select()?.parameters.ok_or(Error::Missing)?;
        if [remote.spi_client, remote.spi_server]
            .iter()
            .any(|spi| *spi == self.local.spi_client || *spi == self.local.spi_server)
        {
            return Err(Error::Syntax);
        }
        self.server[..value.len()].copy_from_slice(value.as_bytes());
        self.server_len = value.len();
        self.remote = Some(remote);
        self.ticket = Some(ticket);
        Ok(())
    }
    pub fn protected_headers(&self, encoder: &mut Encoder<'_>) -> Result<(), Error> {
        if self.generation == 0 {
            return Err(Error::Stale);
        }
        if self.remote.is_none() {
            return Err(Error::Missing);
        }
        self.initial_headers(encoder)?;
        encoder.header("Security-Verify", self.server())
    }
    pub fn client(&self) -> &str {
        core::str::from_utf8(&self.client[..self.client_len]).unwrap_or("")
    }
    pub fn server(&self) -> &str {
        core::str::from_utf8(&self.server[..self.server_len]).unwrap_or("")
    }
    fn check(&self, generation: u64, now: u64) -> Result<(), Error> {
        if self.generation == 0 || generation != self.generation {
            Err(Error::Stale)
        } else if now < self.created {
            Err(Error::ClockRollback)
        } else if now >= self.expires {
            Err(Error::Expired)
        } else {
            Ok(())
        }
    }
    /// Installs four selectors/SAs only from one consumed UICC-derived context.
    /// AKA v2 key masking is implemented by Digest, but its operator mapping to
    /// 128-bit IMS access keys is not inferred or silently truncated here.
    pub fn install(
        self,
        generation: u64,
        now: u64,
        keys: SessionKeys,
        local: IpAddr,
        peer: IpAddr,
    ) -> Result<Access, Error> {
        self.check(generation, now)?;
        if self.ticket != Some(keys.ticket) {
            return Err(Error::Stale);
        }
        if now >= keys.deadline {
            return Err(Error::Expired);
        }
        if keys.algorithm != Algorithm::AkaV1Md5 || keys.len != 16 {
            return Err(Error::Unsupported);
        }
        if local.is_unspecified()
            || local.is_multicast()
            || peer.is_unspecified()
            || peer.is_multicast()
            || local.is_ipv4() != peer.is_ipv4()
            || local == peer
        {
            return Err(Error::Syntax);
        }
        let remote = self.remote.ok_or(Error::Missing)?;
        let mut key = Zeroizing::new([0; 16]);
        key.copy_from_slice(&keys.cipher[..16]);
        let salt = unique_salt_base(&keys)?;
        let config = |spi| Configuration {
            spi,
            generation,
            expires_at_ms: self.expires,
            max_packets: 1_000_000,
            max_bytes: 1 << 30,
        };
        let mut nonce_context = Zeroizing::new([0; 20]);
        nonce_context[..16].copy_from_slice(&*key);
        nonce_context[16..].copy_from_slice(&salt);
        let uc = Outbound::new(
            config(remote.spi_server),
            key.clone(),
            salt_for(salt, 0, 0),
            now,
        )
        .map_err(|_| Error::Authentication)?;
        let us = Outbound::new(
            config(remote.spi_client),
            key.clone(),
            salt_for(salt, 0, 1),
            now,
        )
        .map_err(|_| Error::Authentication)?;
        let pc = Inbound::new(
            config(self.local.spi_server),
            key.clone(),
            salt_for(salt, 1, 0),
            now,
        )
        .map_err(|_| Error::Authentication)?;
        let ps = Inbound::new(
            config(self.local.spi_client),
            key,
            salt_for(salt, 1, 1),
            now,
        )
        .map_err(|_| Error::Authentication)?;
        Ok(Access {
            agreement: self,
            now,
            local,
            peer,
            nonce_context,
            out_client: uc,
            out_server: us,
            in_server: pc,
            in_client: ps,
        })
    }
}
impl Drop for Agreement {
    fn drop(&mut self) {
        self.client.zeroize();
        self.server.zeroize();
    }
}

/// The SHA-256 KDF from TS33.220 Annex B, with TS33.203 Annex I inputs.
fn unique_salt_base(keys: &SessionKeys) -> Result<[u8; 4], Error> {
    let mut combined = Zeroizing::new([0; 32]);
    combined[..16].copy_from_slice(&keys.cipher[..16]);
    combined[16..].copy_from_slice(&keys.integrity[..16]);
    let mut mac = Hmac::<Sha256>::new_from_slice(&*combined).map_err(|_| Error::Authentication)?;
    mac.update(&[0x59]);
    mac.update(b"AES_GCM_SALT");
    mac.update(&[0, 12]);
    let mut digest = mac.finalize().into_bytes();
    let salt = [digest[28], digest[29], digest[30], digest[31]];
    digest.zeroize();
    Ok(salt)
}
fn salt_for(mut salt: [u8; 4], direction: u8, source_role: u8) -> [u8; 4] {
    salt[3] ^= direction | (source_role << 1);
    salt
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Client,
    Server,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Route {
    pub source: IpAddr,
    pub destination: IpAddr,
    pub source_port: u16,
    pub destination_port: u16,
}
pub struct Access {
    agreement: Agreement,
    now: u64,
    local: IpAddr,
    peer: IpAddr,
    // Additional owned key/salt copy detects AEAD nonce reuse across rekey.
    // Zeroizing erases it on drop; never exported or formatted.
    nonce_context: Zeroizing<[u8; 20]>,
    out_client: Outbound,
    out_server: Outbound,
    in_server: Inbound,
    in_client: Inbound,
}
pub struct Received<'a> {
    pub role: Role,
    pub protocol: u8,
    pub payload: &'a [u8],
}
impl Access {
    fn check(&mut self, generation: u64, now: u64) -> Result<(), Error> {
        if let Err(error) = self.agreement.check(generation, now) {
            if matches!(error, Error::Expired | Error::ClockRollback) {
                self.revoke();
            }
            return Err(error);
        }
        // All four SAs share one monotonic owner. A direction that was idle
        // cannot hide a rollback observed after traffic on another direction.
        if now < self.now {
            self.revoke();
            return Err(Error::ClockRollback);
        }
        self.now = now;
        Ok(())
    }
    pub fn route(&self, role: Role) -> Route {
        let remote = self.agreement.remote.unwrap_or(self.agreement.local);
        match role {
            Role::Client => Route {
                source: self.local,
                destination: self.peer,
                source_port: self.agreement.local.ports.client,
                destination_port: remote.ports.server,
            },
            Role::Server => Route {
                source: self.local,
                destination: self.peer,
                source_port: self.agreement.local.ports.server,
                destination_port: remote.ports.client,
            },
        }
    }
    pub fn protected_headers(&self, encoder: &mut Encoder<'_>) -> Result<(), Error> {
        self.agreement.protected_headers(encoder)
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
        self.check(generation, now)?;
        let route = self.route(role);
        ports(protocol, payload, route.source_port, route.destination_port)?;
        match role {
            Role::Client => &mut self.out_client,
            Role::Server => &mut self.out_server,
        }
        .seal(generation, now, protocol, payload, out)
        .map_err(|_| Error::Authentication)
    }
    pub fn open<'a>(
        &mut self,
        generation: u64,
        now: u64,
        source: IpAddr,
        destination: IpAddr,
        packet: &[u8],
        scratch: &'a mut [u8],
    ) -> Result<Received<'a>, Error> {
        self.check(generation, now)?;
        if source != self.peer || destination != self.local || packet.len() < 4 {
            return Err(Error::Authentication);
        }
        let spi = u32::from_be_bytes([packet[0], packet[1], packet[2], packet[3]]);
        let role = if spi == self.agreement.local.spi_client {
            Role::Client
        } else if spi == self.agreement.local.spi_server {
            Role::Server
        } else {
            return Err(Error::Authentication);
        };
        let (length, protocol) = {
            let authenticated = match role {
                Role::Client => &mut self.in_client,
                Role::Server => &mut self.in_server,
            }
            .open(generation, now, packet, scratch)
            .map_err(|_| Error::Authentication)?;
            (authenticated.payload.len(), authenticated.next_header)
        };
        let route = self.route(role);
        if let Err(error) = ports(
            protocol,
            &scratch[..length],
            route.destination_port,
            route.source_port,
        ) {
            scratch[..length].zeroize();
            return Err(error);
        }
        Ok(Received {
            role,
            protocol,
            payload: &scratch[..length],
        })
    }
    pub fn revoke(&mut self) {
        self.nonce_context.zeroize();
        self.out_client.revoke();
        self.out_server.revoke();
        self.in_client.revoke();
        self.in_server.revoke();
        self.agreement.generation = 0;
    }
}
impl Drop for Access {
    fn drop(&mut self) {
        self.revoke();
    }
}
fn ports(protocol: u8, payload: &[u8], source: u16, destination: u16) -> Result<(), Error> {
    if payload.len() < 8
        || u16::from_be_bytes([payload[0], payload[1]]) != source
        || u16::from_be_bytes([payload[2], payload[3]]) != destination
    {
        return Err(Error::Authentication);
    }
    match protocol {
        17 if usize::from(u16::from_be_bytes([payload[4], payload[5]])) == payload.len() => Ok(()),
        6 if payload.len() >= 20
            && usize::from(payload[12] >> 4) * 4 >= 20
            && usize::from(payload[12] >> 4) * 4 <= payload.len() =>
        {
            Ok(())
        }
        _ => Err(Error::Unsupported),
    }
}
struct Writer<'a> {
    bytes: &'a mut [u8],
    len: usize,
}
impl Write for Writer<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let end = self.len.checked_add(s.len()).ok_or(core::fmt::Error)?;
        let out = self.bytes.get_mut(self.len..end).ok_or(core::fmt::Error)?;
        out.copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}
