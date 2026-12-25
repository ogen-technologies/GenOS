//! Digest AKA challenge framing, RFC 3310. Decoding RAND/AUTN does not verify
//! the network: only the admitted USIM/ISIM authentication operation may do so.
//! This module never derives a permanent key or fabricates a Digest response.

use crate::{Error, sip::token};
use base64ct::{Base64, Encoding};
use zeroize::{Zeroize, Zeroizing};

pub const MAX_CHALLENGE_BYTES: usize = 4096;
pub const MAX_NONCE_BYTES: usize = 256;
const MAX_PARAMETERS: usize = 24;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Algorithm {
    AkaV1Md5,
    AkaV2Md5,
    AkaV2Sha256,
}
impl Algorithm {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AkaV1Md5 => "AKAv1-MD5",
            Self::AkaV2Md5 => "AKAv2-MD5",
            Self::AkaV2Sha256 => "AKAv2-SHA-256",
        }
    }
    const fn strength(self) -> u8 {
        match self {
            Self::AkaV1Md5 => 1,
            Self::AkaV2Md5 => 2,
            Self::AkaV2Sha256 => 3,
        }
    }
}

/// Select the strongest supported challenge across separate header instances.
/// A trusted operator policy chooses the minimum; MD5 is legacy interoperability.
pub fn select<'a>(
    values: impl IntoIterator<Item = &'a str>,
    minimum: Algorithm,
) -> Result<Challenge<'a>, Error> {
    let mut selected: Option<Challenge<'a>> = None;
    for (index, value) in values.into_iter().enumerate() {
        if index == 8 {
            return Err(Error::Capacity);
        }
        let challenge = match parse(value) {
            Ok(value) => value,
            Err(Error::Unsupported) => continue,
            Err(error) => return Err(error),
        };
        if challenge.algorithm.strength() < minimum.strength() {
            continue;
        }
        if selected
            .as_ref()
            .is_none_or(|old| challenge.algorithm.strength() > old.algorithm.strength())
        {
            selected = Some(challenge);
        }
    }
    selected.ok_or(Error::Unsupported)
}

/// Borrowed private identity/challenge data deliberately has no Debug.
pub struct Challenge<'a> {
    pub realm: &'a str,
    pub nonce: &'a str,
    pub opaque: Option<&'a str>,
    pub algorithm: Algorithm,
    pub auth: bool,
    pub auth_int: bool,
    pub stale: bool,
}

impl Challenge<'_> {
    pub fn decode_nonce(&self) -> Result<AkaChallenge, Error> {
        let mut scratch = Zeroizing::new([0; MAX_NONCE_BYTES]);
        let decoded = Base64::decode(self.nonce, &mut *scratch).map_err(|_| Error::Syntax)?;
        if decoded.len() < 32 {
            return Err(Error::Syntax);
        }
        let mut challenge = AkaChallenge {
            rand: [0; 16],
            autn: [0; 16],
            server: [0; MAX_NONCE_BYTES - 32],
            server_len: decoded.len() - 32,
        };
        challenge.rand.copy_from_slice(&decoded[..16]);
        challenge.autn.copy_from_slice(&decoded[16..32]);
        challenge.server[..challenge.server_len].copy_from_slice(&decoded[32..]);
        Ok(challenge)
    }
}

pub struct AkaChallenge {
    rand: [u8; 16],
    autn: [u8; 16],
    server: [u8; MAX_NONCE_BYTES - 32],
    server_len: usize,
}
impl AkaChallenge {
    pub const fn rand(&self) -> &[u8; 16] {
        &self.rand
    }
    pub const fn autn(&self) -> &[u8; 16] {
        &self.autn
    }
    pub fn server_data(&self) -> &[u8] {
        &self.server[..self.server_len]
    }
}
impl Drop for AkaChallenge {
    fn drop(&mut self) {
        self.rand.zeroize();
        self.autn.zeroize();
        self.server.zeroize();
        self.server_len.zeroize();
    }
}

/// Parses one Digest challenge, never a comma-concatenated list of schemes.
/// Unknown parameters are tolerated but duplicate names are rejected. Escaped
/// quoted strings return Unsupported rather than a differently interpreted ID.
/// A plain MD5 challenge never silently downgrades an AKA request.
pub fn parse(input: &str) -> Result<Challenge<'_>, Error> {
    if input.len() > MAX_CHALLENGE_BYTES {
        return Err(Error::Capacity);
    }
    if input.bytes().any(|b| b < 32 && b != b'\t' || b == 127) {
        return Err(Error::Syntax);
    }
    let split = input.find([' ', '\t']).ok_or(Error::Syntax)?;
    if !input[..split].eq_ignore_ascii_case("Digest") {
        return Err(Error::Unsupported);
    }
    let mut remaining = trim(&input[split..]);
    let mut seen: [Option<&str>; MAX_PARAMETERS] = [None; MAX_PARAMETERS];
    let mut count = 0;
    let (mut realm, mut nonce, mut opaque, mut algorithm) = (None, None, None, None);
    let (mut auth, mut auth_int, mut stale) = (false, false, false);
    while !remaining.is_empty() {
        if count == MAX_PARAMETERS {
            return Err(Error::Capacity);
        }
        let end = remaining.bytes().take_while(|b| token(*b)).count();
        if end == 0 {
            return Err(Error::Syntax);
        }
        let name = &remaining[..end];
        if seen[..count]
            .iter()
            .flatten()
            .any(|old| old.eq_ignore_ascii_case(name))
        {
            return Err(Error::Duplicate);
        }
        seen[count] = Some(name);
        count += 1;
        remaining = trim(&remaining[end..]);
        remaining = trim(remaining.strip_prefix('=').ok_or(Error::Syntax)?);
        let (value, quoted) = if let Some(rest) = remaining.strip_prefix('"') {
            let end = rest.find('"').ok_or(Error::Syntax)?;
            let value = &rest[..end];
            if value.contains('\\') {
                return Err(Error::Unsupported);
            }
            remaining = &rest[end + 1..];
            (value, true)
        } else {
            let end = remaining.bytes().take_while(|b| token(*b)).count();
            if end == 0 {
                return Err(Error::Syntax);
            }
            let value = &remaining[..end];
            remaining = &remaining[end..];
            (value, false)
        };
        if name.eq_ignore_ascii_case("realm") {
            if !quoted || value.is_empty() || value.len() > 256 {
                return Err(Error::Syntax);
            }
            realm = Some(value);
        } else if name.eq_ignore_ascii_case("nonce") {
            if !quoted || value.is_empty() || value.len() > MAX_NONCE_BYTES.div_ceil(3) * 4 {
                return Err(Error::Syntax);
            }
            nonce = Some(value);
        } else if name.eq_ignore_ascii_case("opaque") {
            if !quoted {
                return Err(Error::Syntax);
            }
            opaque = Some(value);
        } else if name.eq_ignore_ascii_case("algorithm") {
            algorithm = Some(if value.eq_ignore_ascii_case("AKAv1-MD5") {
                Algorithm::AkaV1Md5
            } else if value.eq_ignore_ascii_case("AKAv2-MD5") {
                Algorithm::AkaV2Md5
            } else if value.eq_ignore_ascii_case("AKAv2-SHA-256") {
                Algorithm::AkaV2Sha256
            } else {
                return Err(Error::Unsupported);
            });
        } else if name.eq_ignore_ascii_case("qop") {
            if !quoted {
                return Err(Error::Syntax);
            }
            for option in value.split(',').map(trim) {
                if option == "auth" {
                    if auth {
                        return Err(Error::Duplicate);
                    }
                    auth = true;
                } else if option == "auth-int" {
                    if auth_int {
                        return Err(Error::Duplicate);
                    }
                    auth_int = true;
                } else if option.is_empty() || !option.bytes().all(token) {
                    return Err(Error::Syntax);
                }
            }
        } else if name.eq_ignore_ascii_case("stale") {
            stale = if value.eq_ignore_ascii_case("true") {
                true
            } else if value.eq_ignore_ascii_case("false") {
                false
            } else {
                return Err(Error::Syntax);
            };
        }
        remaining = trim(remaining);
        if remaining.is_empty() {
            break;
        }
        remaining = trim(remaining.strip_prefix(',').ok_or(Error::Syntax)?);
        if remaining.is_empty() {
            return Err(Error::Syntax);
        }
    }
    // The bounded IMS profile requires qop and explicit AKA, preventing the
    // legacy no-qop/MD5 defaults from turning into an authentication downgrade.
    if !auth && !auth_int {
        return Err(Error::Unsupported);
    }
    Ok(Challenge {
        realm: realm.ok_or(Error::Missing)?,
        nonce: nonce.ok_or(Error::Missing)?,
        opaque,
        algorithm: algorithm.ok_or(Error::Unsupported)?,
        auth,
        auth_int,
        stale,
    })
}

fn trim(input: &str) -> &str {
    input.trim_matches([' ', '\t'])
}
