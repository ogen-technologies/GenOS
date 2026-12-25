//! Service-owned carrier configuration; configuration never proves connectivity.
//!
//! One profile is explicitly bound to a subscription and modem generation. The
//! BSP owns PDP activation, routing, DNS and PAP/CHAP execution. Credentials and
//! URLs must stay outside public snapshots and are erased with their owner.
use crate::{Error, SubscriptionId, Text};
use zeroize::Zeroize;

/// Private service admission captured from the actual cellular projection and
/// backend identity. Recreate before every progression; this is never an app
/// capability. Both OS first unlock and an observed SIM Ready state are required.
pub struct Admission {
    binding: Binding,
    stable_sim: [u8; 32],
    modem_identity: [u8; 32],
}
impl Admission {
    pub fn from_snapshot(
        snapshot: &crate::Snapshot,
        identity: &crate::SubscriptionIdentity,
        subscription: SubscriptionId,
    ) -> Result<Self, Error> {
        if !snapshot.first_unlock_done || snapshot.locked {
            return Err(Error::Locked);
        }
        if !snapshot.allowed {
            return Err(Error::Forbidden);
        }
        let sim = snapshot
            .subscriptions
            .iter()
            .flatten()
            .find(|s| s.id == subscription)
            .ok_or(Error::Stale)?;
        if sim.sim != crate::SimState::Ready {
            return Err(Error::SimLocked);
        }
        if identity.stable_sim == [0; 32] || identity.modem_identity == [0; 32] {
            return Err(Error::Unavailable);
        }
        Ok(Self {
            binding: Binding::new(subscription, snapshot.modem_epoch)?,
            stable_sim: identity.stable_sim,
            modem_identity: identity.modem_identity,
        })
    }
    pub fn binding(&self) -> Binding {
        self.binding
    }
    pub fn stable_sim(&self) -> &[u8; 32] {
        &self.stable_sim
    }
    pub fn modem_identity(&self) -> &[u8; 32] {
        &self.modem_identity
    }
}
impl core::fmt::Debug for Admission {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Admission([redacted])")
    }
}
impl Drop for Admission {
    fn drop(&mut self) {
        self.stable_sim.zeroize();
        self.modem_identity.zeroize();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EuiccPort {
    pub slot: u8,
    pub port: u8,
}
/// Exclusive logical channel observed and reserved by the BSP. Epoch changes
/// whenever selection, channel ownership or the physical card may have changed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ApduSession {
    pub port: EuiccPort,
    pub channel: u8,
    pub epoch: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfilePresence {
    Empty,
    Present,
}
/// Trusted BSP observation after SELECT ISD-R, EID and profile enumeration.
/// Empty means the selected eUICC actually returned an empty profile list;
/// modem "SIM absent" or a failed PIN query cannot manufacture this fact.
pub struct EuiccIdentity {
    pub binding: Binding,
    pub session: ApduSession,
    pub eid: [u8; 16],
    pub card_identity: [u8; 32],
    pub modem_identity: [u8; 32],
    pub profiles: ProfilePresence,
}
impl Drop for EuiccIdentity {
    fn drop(&mut self) {
        self.eid.zeroize();
        self.card_identity.zeroize();
        self.modem_identity.zeroize();
    }
}
pub struct EuiccAdmission {
    identity: EuiccIdentity,
}
impl EuiccAdmission {
    pub fn from_snapshot(
        snapshot: &crate::Snapshot,
        identity: EuiccIdentity,
    ) -> Result<Self, Error> {
        if !snapshot.first_unlock_done || snapshot.locked {
            return Err(Error::Locked);
        }
        if !snapshot.allowed {
            return Err(Error::Forbidden);
        }
        if identity.binding.modem_epoch != snapshot.modem_epoch {
            return Err(Error::Stale);
        }
        if identity.session.epoch == 0
            || identity.session.channel > 19
            || identity.eid == [0; 16]
            || identity.eid.iter().any(|b| b & 15 > 9 || b >> 4 > 9)
            || identity.card_identity == [0; 32]
            || identity.modem_identity == [0; 32]
        {
            return Err(Error::Invalid);
        }
        let sim = snapshot
            .subscriptions
            .iter()
            .flatten()
            .find(|s| s.id == identity.binding.subscription)
            .ok_or(Error::Stale)?;
        if sim.kind
            != (crate::SimKind::Esim {
                slot: identity.session.port.slot,
                port: identity.session.port.port,
            })
        {
            return Err(Error::Stale);
        }
        match (identity.profiles, sim.sim) {
            (ProfilePresence::Empty, crate::SimState::Unknown)
            | (ProfilePresence::Present, crate::SimState::Ready) => {}
            (_, crate::SimState::PinRequired | crate::SimState::PukRequired) => {
                return Err(Error::SimLocked);
            }
            _ => return Err(Error::Unavailable),
        }
        Ok(Self { identity })
    }
    pub fn eid(&self) -> &[u8; 16] {
        &self.identity.eid
    }
    pub fn session(&self) -> ApduSession {
        self.identity.session
    }
    pub fn profiles(&self) -> ProfilePresence {
        self.identity.profiles
    }
}
mod sealed {
    pub trait Sealed {}
    impl Sealed for super::Admission {}
    impl Sealed for super::EuiccAdmission {}
}
/// Service-only admission accepted by eUICC owners. MMS continues to require
/// Admission and can never consume the empty-card admission.
pub trait EuiccAuthority: sealed::Sealed {
    fn binding(&self) -> Binding;
    fn stable_sim(&self) -> &[u8; 32];
    fn modem_identity(&self) -> &[u8; 32];
    fn apdu_session(&self) -> Option<ApduSession>;
    fn check_target(&self, eid: &[u8; 16], channel: u8) -> Result<(), Error>;
}
impl EuiccAuthority for Admission {
    fn binding(&self) -> Binding {
        self.binding
    }
    fn stable_sim(&self) -> &[u8; 32] {
        &self.stable_sim
    }
    fn modem_identity(&self) -> &[u8; 32] {
        &self.modem_identity
    }
    fn apdu_session(&self) -> Option<ApduSession> {
        None
    }
    fn check_target(&self, _: &[u8; 16], channel: u8) -> Result<(), Error> {
        if channel > 19 {
            Err(Error::Invalid)
        } else {
            Ok(())
        }
    }
}
impl EuiccAuthority for EuiccAdmission {
    fn binding(&self) -> Binding {
        self.identity.binding
    }
    fn stable_sim(&self) -> &[u8; 32] {
        &self.identity.card_identity
    }
    fn modem_identity(&self) -> &[u8; 32] {
        &self.identity.modem_identity
    }
    fn apdu_session(&self) -> Option<ApduSession> {
        Some(self.identity.session)
    }
    fn check_target(&self, eid: &[u8; 16], channel: u8) -> Result<(), Error> {
        if eid != &self.identity.eid || channel != self.identity.session.channel {
            Err(Error::Stale)
        } else {
            Ok(())
        }
    }
}

pub const MAX_APN: usize = 100;
pub const MAX_CREDENTIAL: usize = 127;
pub const MAX_URL: usize = 512;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Binding {
    pub subscription: SubscriptionId,
    pub modem_epoch: u64,
}
impl Binding {
    pub fn new(subscription: SubscriptionId, modem_epoch: u64) -> Result<Self, Error> {
        if modem_epoch == 0 {
            return Err(Error::Invalid);
        }
        Ok(Self {
            subscription,
            modem_epoch,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Internet,
    Ims,
    Mms,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RouteKey {
    pub kind: RouteKind,
    pub id: u64,
    pub generation: u64,
    pub revision: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteKind {
    Cellular,
    Wifi,
}
/// Effective route observation supplied by the connectivity/network owner,
/// after association and address configuration, within the current policy.
pub struct WifiObservation {
    pub key: RouteKey,
    pub allowed: bool,
    pub associated: bool,
    pub addressed: bool,
}
#[derive(Clone, Copy)]
pub struct WifiSelection {
    key: RouteKey,
}
impl WifiSelection {
    pub fn choose(chosen: RouteKey, observed: &WifiObservation) -> Result<Self, Error> {
        if chosen.kind != RouteKind::Wifi
            || chosen.id == 0
            || chosen.generation == 0
            || chosen.revision == 0
        {
            return Err(Error::Invalid);
        }
        if chosen != observed.key {
            return Err(Error::Stale);
        }
        if !observed.allowed {
            return Err(Error::Forbidden);
        }
        if !observed.associated || !observed.addressed {
            return Err(Error::Unavailable);
        }
        Ok(Self { key: chosen })
    }
    pub fn key(&self) -> RouteKey {
        self.key
    }
}
#[derive(Clone, Copy)]
pub enum RouteChoice<'a> {
    Cellular {
        profile: &'a Profile,
        admission: &'a Admission,
    },
    Wifi(WifiSelection),
}
impl RouteChoice<'_> {
    pub fn key(self) -> Result<RouteKey, Error> {
        match self {
            Self::Wifi(w) => Ok(w.key),
            Self::Cellular { profile, admission } => {
                profile.select(admission.binding(), Role::Internet)?;
                Ok(RouteKey {
                    kind: RouteKind::Cellular,
                    id: profile.binding().subscription.raw(),
                    generation: profile.binding().modem_epoch,
                    revision: profile.revision(),
                })
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Roles(u8);
impl Roles {
    pub const fn one(role: Role) -> Self {
        Self(1 << role as u8)
    }
    pub const fn with(self, role: Role) -> Self {
        Self(self.0 | (1 << role as u8))
    }
    pub const fn contains(self, role: Role) -> bool {
        self.0 & (1 << role as u8) != 0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IpFamily {
    V4,
    V6,
    Dual,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthMethod {
    Pap,
    Chap,
    PapOrChap,
}

/// No Clone or content-bearing Debug; explicit exposure is service-only.
pub struct Credentials {
    method: AuthMethod,
    username: [u8; MAX_CREDENTIAL],
    username_len: usize,
    password: [u8; MAX_CREDENTIAL],
    password_len: usize,
}
impl Credentials {
    pub fn new(method: AuthMethod, username: &[u8], password: &[u8]) -> Result<Self, Error> {
        if username.len() > MAX_CREDENTIAL || password.len() > MAX_CREDENTIAL {
            return Err(Error::Bounds);
        }
        // CR/LF/NUL cannot be safely represented by the baseline modem adapters.
        if username
            .iter()
            .chain(password)
            .any(|c| matches!(c, 0 | b'\r' | b'\n'))
        {
            return Err(Error::Invalid);
        }
        let mut value = Self {
            method,
            username: [0; MAX_CREDENTIAL],
            username_len: username.len(),
            password: [0; MAX_CREDENTIAL],
            password_len: password.len(),
        };
        value.username[..username.len()].copy_from_slice(username);
        value.password[..password.len()].copy_from_slice(password);
        Ok(value)
    }
    pub fn method(&self) -> AuthMethod {
        self.method
    }
    pub fn username(&self) -> &[u8] {
        &self.username[..self.username_len]
    }
    pub fn password(&self) -> &[u8] {
        &self.password[..self.password_len]
    }
    pub fn clear(&mut self) {
        self.username.zeroize();
        self.password.zeroize();
        self.username_len.zeroize();
        self.password_len.zeroize();
    }
}
impl core::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Credentials([redacted])")
    }
}
impl Drop for Credentials {
    fn drop(&mut self) {
        self.clear();
    }
}

/// Validated ASCII HTTP(S) URI (RFC 3986 subset). No user-info, fragments,
/// percent-encoded host, IPv6 zone ID, relative URI, or implicit proxy port.
#[derive(Clone, Eq, PartialEq)]
pub struct HttpUrl {
    value: Text<MAX_URL>,
    host_start: usize,
    host_end: usize,
    port: u16,
    tls: bool,
}
impl HttpUrl {
    pub fn new(value: &str) -> Result<Self, Error> {
        if value.len() > MAX_URL {
            return Err(Error::Bounds);
        }
        let (tls, offset) = if value.starts_with("https://") {
            (true, 8)
        } else if value.starts_with("http://") {
            (false, 7)
        } else {
            return Err(Error::Unsupported);
        };
        let rest = &value[offset..];
        let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        let (host, port, bracket) = if let Some(inner) = authority.strip_prefix('[') {
            let end = inner.find(']').ok_or(Error::Invalid)?;
            let host = &inner[..end];
            host.parse::<core::net::Ipv6Addr>()
                .map_err(|_| Error::Invalid)?;
            (host, &inner[end + 1..], true)
        } else {
            let end = authority.find(':').unwrap_or(authority.len());
            let host = &authority[..end];
            validate_host(host)?;
            (host, &authority[end..], false)
        };
        let port = if port.is_empty() {
            if tls { 443 } else { 80 }
        } else {
            parse_port(port.strip_prefix(':').ok_or(Error::Invalid)?)?
        };
        let tail = &rest.as_bytes()[authority_end..];
        let mut i = 0;
        while i < tail.len() {
            let c = tail[i];
            if c == b'%' {
                if i + 2 >= tail.len()
                    || !tail[i + 1].is_ascii_hexdigit()
                    || !tail[i + 2].is_ascii_hexdigit()
                {
                    return Err(Error::Invalid);
                }
                i += 3;
                continue;
            }
            if !c.is_ascii_alphanumeric() && !b"-._~!$&'()*+,;=:@/?".contains(&c) {
                return Err(Error::Invalid);
            }
            i += 1;
        }
        let host_start = offset + usize::from(bracket);
        Ok(Self {
            value: Text::new(value)?,
            host_start,
            host_end: host_start + host.len(),
            port,
            tls,
        })
    }
    pub fn as_str(&self) -> &str {
        self.value.as_str()
    }
    pub fn host(&self) -> &str {
        &self.value.as_str()[self.host_start..self.host_end]
    }
    pub fn port(&self) -> u16 {
        self.port
    }
    pub fn tls(&self) -> bool {
        self.tls
    }
    pub fn same_origin(&self, other: &Self) -> bool {
        self.tls == other.tls
            && self.port == other.port
            && self.host().eq_ignore_ascii_case(other.host())
    }
}
impl core::fmt::Debug for HttpUrl {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("HttpUrl([redacted])")
    }
}

fn parse_port(value: &str) -> Result<u16, Error> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::Invalid);
    }
    let port = value.parse::<u16>().map_err(|_| Error::Invalid)?;
    if port == 0 {
        return Err(Error::Invalid);
    }
    Ok(port)
}
fn validate_host(value: &str) -> Result<(), Error> {
    if value.is_empty() || value.len() > 253 {
        return Err(Error::Invalid);
    }
    if value.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return value
            .parse::<core::net::Ipv4Addr>()
            .map(|_| ())
            .map_err(|_| Error::Invalid);
    }
    validate_labels(value)
}
fn validate_labels(value: &str) -> Result<(), Error> {
    for label in value.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(Error::Invalid);
        }
    }
    Ok(())
}

/// HTTP forward proxy; authentication and WAP/WSP gateways are not implied.
#[derive(Debug)]
pub struct Proxy {
    host: Text<253>,
    port: u16,
}
impl Proxy {
    pub fn new(host: &str, port: u16) -> Result<Self, Error> {
        if port == 0 {
            return Err(Error::Invalid);
        }
        if host.contains(':') {
            host.parse::<core::net::Ipv6Addr>()
                .map_err(|_| Error::Invalid)?;
        } else {
            validate_host(host)?;
        }
        Ok(Self {
            host: Text::new(host)?,
            port,
        })
    }
    pub fn host(&self) -> &str {
        self.host.as_str()
    }
    pub fn port(&self) -> u16 {
        self.port
    }
}

#[derive(Debug)]
pub struct MmsSettings {
    mmsc: HttpUrl,
    proxy: Option<Proxy>,
    max_bytes: usize,
}
impl MmsSettings {
    pub fn new(mmsc: HttpUrl, proxy: Option<Proxy>, max_bytes: usize) -> Result<Self, Error> {
        if max_bytes == 0 || max_bytes > crate::mms::MAX_PDU {
            return Err(Error::Bounds);
        }
        Ok(Self {
            mmsc,
            proxy,
            max_bytes,
        })
    }
    pub fn mmsc(&self) -> &HttpUrl {
        &self.mmsc
    }
    pub fn proxy(&self) -> Option<&Proxy> {
        self.proxy.as_ref()
    }
    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }
    /// Notification input does not authorize arbitrary network destinations.
    /// Cross-origin retrieval requires a future explicit carrier allowlist.
    pub fn permits(&self, url: &HttpUrl) -> bool {
        self.mmsc.same_origin(url)
    }
}

#[derive(Debug)]
pub struct Profile {
    binding: Binding,
    revision: u64,
    apn: Text<MAX_APN>,
    roles: Roles,
    family: IpFamily,
    credentials: Option<Credentials>,
    mms: Option<MmsSettings>,
}
impl Profile {
    pub fn new(
        binding: Binding,
        revision: u64,
        apn: &str,
        roles: Roles,
        family: IpFamily,
        credentials: Option<Credentials>,
        mms: Option<MmsSettings>,
    ) -> Result<Self, Error> {
        if binding.modem_epoch == 0 || revision == 0 || roles.contains(Role::Mms) != mms.is_some() {
            return Err(Error::Invalid);
        }
        if apn.is_empty() || apn.len() > MAX_APN {
            return Err(Error::Bounds);
        }
        validate_labels(apn)?;
        Ok(Self {
            binding,
            revision,
            apn: Text::new(apn)?,
            roles,
            family,
            credentials,
            mms,
        })
    }
    pub fn binding(&self) -> Binding {
        self.binding
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn apn(&self) -> &str {
        self.apn.as_str()
    }
    pub fn roles(&self) -> Roles {
        self.roles
    }
    pub fn family(&self) -> IpFamily {
        self.family
    }
    pub fn credentials(&self) -> Option<&Credentials> {
        self.credentials.as_ref()
    }
    pub fn mms(&self) -> Option<&MmsSettings> {
        self.mms.as_ref()
    }
    pub fn select(&self, binding: Binding, role: Role) -> Result<(), Error> {
        if self.binding != binding {
            return Err(Error::Stale);
        }
        if !self.roles.contains(role) {
            return Err(Error::Unsupported);
        }
        Ok(())
    }
}
