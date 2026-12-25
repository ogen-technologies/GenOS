//! Identity responses are trusted only in the supervisor, never from an app ABI.
use crate::Error;
pub const DOMAIN: &str = "ogen-technologies.com";
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AccountId(pub [u8; 32]);
/// Public identity of the local encrypted profile. It is not a decryption key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProfileId(pub [u8; 16]);
/// Storage ownership is independent from authentication to an online account.
/// A temporary scope is selected explicitly and never used as a fallback for
/// a failed local unlock or a failed persistent write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataScope {
    LocalPersistent(ProfileId),
    Temporary,
    Account(AccountId),
}
impl DataScope {
    pub const fn persistent(self) -> bool {
        !matches!(self, Self::Temporary)
    }
    pub const fn permits(self, feature: Feature, online: bool, consent: bool) -> bool {
        match feature {
            Feature::TemporaryData => true,
            Feature::PersistentData | Feature::SaveContact => self.persistent(),
            Feature::Cloud => matches!(self, Self::Account(_)) && online && consent,
        }
    }
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Session {
    #[default]
    Guest,
    Account(AccountId),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Feature {
    TemporaryData,
    PersistentData,
    SaveContact,
    Cloud,
}
impl Session {
    pub fn permits(self, feature: Feature, online: bool, consent: bool) -> bool {
        match feature {
            Feature::TemporaryData => true,
            Feature::PersistentData | Feature::SaveContact => matches!(self, Self::Account(_)),
            Feature::Cloud => matches!(self, Self::Account(_)) && online && consent,
        }
    }
}
pub fn valid_address(value: &str) -> bool {
    let Some((name, domain)) = value.split_once('@') else {
        return false;
    };
    domain.eq_ignore_ascii_case(DOMAIN)
        && !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..")
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdentityStrength {
    Development,
    Hardware,
}
pub struct DeviceIdentity {
    pub id: [u8; 32],
    pub strength: IdentityStrength,
}
pub struct LoginChallenge {
    pub id: [u8; 32],
    pub expires_in: u32,
}
impl Drop for LoginChallenge {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.id.zeroize();
        self.expires_in.zeroize();
    }
}
pub struct VerifiedAccount {
    pub id: AccountId,
}
/// Registration has no code. A production adapter must verify device evidence
/// and enforce one creation per hardware identity atomically at the server.
pub trait Gateway {
    fn available(&self) -> bool {
        true
    }
    fn register(
        &mut self,
        address: &str,
        device: &DeviceIdentity,
        operation: [u8; 32],
    ) -> Result<VerifiedAccount, Error>;
    fn request_code(&mut self, address: &str) -> Result<LoginChallenge, Error>;
    fn verify_code(
        &mut self,
        challenge: &LoginChallenge,
        code: &mut [u8],
    ) -> Result<VerifiedAccount, Error>;
}
pub struct UnavailableGateway;
impl Gateway for UnavailableGateway {
    fn available(&self) -> bool {
        false
    }
    fn register(
        &mut self,
        _: &str,
        _: &DeviceIdentity,
        _: [u8; 32],
    ) -> Result<VerifiedAccount, Error> {
        Err(Error::Unavailable)
    }
    fn request_code(&mut self, _: &str) -> Result<LoginChallenge, Error> {
        Err(Error::Unavailable)
    }
    fn verify_code(
        &mut self,
        _: &LoginChallenge,
        code: &mut [u8],
    ) -> Result<VerifiedAccount, Error> {
        use zeroize::Zeroize;
        code.zeroize();
        Err(Error::Unavailable)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Intent {
    Register,
    RequestCode,
    VerifyCode,
    Cancel,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Idle,
    CodeSent,
    Unavailable,
    Invalid,
    DeviceUnsupported,
    RegistrationUsed,
    Expired,
    Failed,
}
/// Synchronous gateway contract is executed on the service actor. The actor's
/// security epoch rejects late replies. Tokens and challenges never enter UI.
#[derive(Default)]
pub struct Flow {
    challenge: Option<(LoginChallenge, u64)>,
    operation: Option<Registration>,
    last_time: u64,
}
struct Registration {
    address: [u8; 86],
    len: usize,
    device: [u8; 32],
    operation: [u8; 32],
}
impl Registration {
    fn new(address: &str, device: &DeviceIdentity, operation: [u8; 32]) -> Self {
        let mut value = Self {
            address: [0; 86],
            len: address.len(),
            device: device.id,
            operation,
        };
        value.address[..value.len].copy_from_slice(address.as_bytes());
        value
    }
    fn matches(&self, address: &str, device: &DeviceIdentity) -> bool {
        &self.address[..self.len] == address.as_bytes() && self.device == device.id
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.address.zeroize();
        self.device.zeroize();
        self.operation.zeroize();
    }
}
pub struct Request<'a> {
    pub intent: Intent,
    pub address: &'a str,
    pub code: &'a mut [u8],
    pub device: Option<&'a DeviceIdentity>,
    pub operation: [u8; 32],
    pub now: u64,
}
impl Flow {
    pub fn cancel(&mut self) {
        self.challenge = None;
        self.operation = None;
    }
    pub fn execute(
        &mut self,
        gateway: &mut impl Gateway,
        request: Request<'_>,
    ) -> Result<Option<VerifiedAccount>, Status> {
        let Request {
            intent,
            address,
            code,
            device,
            operation,
            now,
        } = request;
        let result = (|| {
            if intent == Intent::Cancel {
                self.cancel();
                return Ok(None);
            }
            if now < self.last_time {
                self.cancel();
                return Err(Status::Expired);
            }
            self.last_time = now;
            if !gateway.available() {
                return Err(Status::Unavailable);
            }
            match intent {
                Intent::Register => {
                    if !valid_address(address) {
                        return Err(Status::Invalid);
                    }
                    let device = device
                        .filter(|d| d.strength == IdentityStrength::Hardware)
                        .ok_or(Status::DeviceUnsupported)?;
                    // Keep the idempotency key until completion/cancellation so
                    // a lost acknowledgement cannot create a second account.
                    if self
                        .operation
                        .as_ref()
                        .is_none_or(|p| !p.matches(address, device))
                    {
                        self.operation = Some(Registration::new(address, device, operation));
                    }
                    self.challenge = None;
                    let operation = self.operation.as_ref().ok_or(Status::Failed)?.operation;
                    let account = gateway.register(address, device, operation).map_err(|e| {
                        if e == Error::Denied {
                            Status::RegistrationUsed
                        } else {
                            Status::Failed
                        }
                    })?;
                    self.cancel();
                    Ok(Some(account))
                }
                Intent::RequestCode => {
                    self.challenge = None;
                    self.operation = None;
                    if !valid_address(address) {
                        return Err(Status::Invalid);
                    }
                    let challenge = gateway.request_code(address).map_err(|_| Status::Failed)?;
                    if challenge.expires_in == 0 || challenge.expires_in > 3600 {
                        return Err(Status::Failed);
                    }
                    let deadline = now
                        .checked_add(u64::from(challenge.expires_in))
                        .ok_or(Status::Failed)?;
                    self.challenge = Some((challenge, deadline));
                    Ok(None)
                }
                Intent::VerifyCode => {
                    let deadline = self.challenge.as_ref().ok_or(Status::Expired)?.1;
                    if now >= deadline {
                        self.challenge = None;
                        return Err(Status::Expired);
                    }
                    if !(4..=12).contains(&code.len()) || !code.iter().all(u8::is_ascii_digit) {
                        return Err(Status::Invalid);
                    }
                    let (challenge, _) = self.challenge.take().ok_or(Status::Expired)?;
                    gateway
                        .verify_code(&challenge, code)
                        .map(Some)
                        .map_err(|_| Status::Failed)
                }
                Intent::Cancel => Ok(None),
            }
        })();
        use zeroize::Zeroize;
        code.zeroize();
        result
    }
}
