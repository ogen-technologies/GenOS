//! ABI 3 action messages. These values describe work; none grants authority.
use super::*;
use crate::Permissions;
pub const REQUEST_BYTES: usize = 132;
pub const DESCRIPTOR_BYTES: usize = 384;
pub const COMPLETION_BYTES: usize = 80;
pub const GRANT_CAPACITY: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Descriptor {
    pub target: AppId,
    pub application: Text<48>,
    pub action: u16,
    pub key: Text<24>,
    pub title: Text<48>,
    pub parameters: [Option<Parameter>; PARAMETER_CAPACITY],
    pub permissions: Permissions,
    pub account_required: bool,
    pub assistant_allowed: bool,
    pub result: Option<ValueKind>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Failure {
    Denied = 1,
    Cancelled,
    Invalid,
    Unsupported,
    Busy,
    Storage,
    ForegroundRequired,
    Indeterminate,
    Stale,
    AccountRequired,
}
impl From<AppError> for Failure {
    fn from(e: AppError) -> Self {
        match e {
            AppError::Invalid | AppError::Capacity => Self::Invalid,
            AppError::Unsupported => Self::Unsupported,
            AppError::Busy => Self::Busy,
            AppError::Storage => Self::Storage,
            AppError::StaleInstance => Self::Stale,
            AppError::AccountRequired => Self::AccountRequired,
            _ => Self::Denied,
        }
    }
}
impl Failure {
    pub fn label(self) -> &'static str {
        match self {
            Self::Denied => "Action refusée",
            Self::Cancelled => "Action annulée",
            Self::Invalid => "Paramètres invalides",
            Self::Unsupported => "Action incompatible",
            Self::Busy => "Action déjà en cours",
            Self::Storage => "Échec de sauvegarde",
            Self::ForegroundRequired => "Ouvrez l’application pour cet accès",
            Self::Indeterminate => "Résultat non confirmé",
            Self::Stale => "Autorisation expirée",
            Self::AccountRequired => "Compte requis",
        }
    }
}
pub type ResultValue = Result<Option<Value>, Failure>;
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Completion {
    pub request: u32,
    pub result: ResultValue,
}
impl core::fmt::Debug for Completion {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Completion")
            .field("request", &self.request)
            .field("success", &self.result.is_ok())
            .finish_non_exhaustive()
    }
}
impl Completion {
    pub fn clear(&mut self) {
        if let Ok(Some(v)) = &mut self.result {
            v.clear();
        }
        self.result = Err(Failure::Cancelled);
    }
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, AppError> {
        let mut w = Writer::new(out);
        w.bytes(&self.request.to_le_bytes())?;
        match self.result {
            Err(e) => w.byte(e as u8)?,
            Ok(v) => {
                w.byte(0)?;
                let mut i = Invocation::new(1, [v, None, None])?;
                w.bytes(i.payload())?;
                i.clear();
            }
        }
        Ok(w.at)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() > COMPLETION_BYTES {
            return Err(AppError::Invalid);
        }
        let mut r = bytes;
        let request =
            u32::from_le_bytes(take(&mut r, 4)?.try_into().map_err(|_| AppError::Invalid)?);
        let tag = take(&mut r, 1)?[0];
        let result = if tag == 0 {
            let mut i = Invocation::from_payload(1, r)?;
            if i.argument(1).is_some() || i.argument(2).is_some() {
                i.clear();
                return Err(AppError::Invalid);
            }
            let v = i.argument(0);
            i.clear();
            r = &[];
            Ok(v)
        } else {
            Err(match tag {
                1 => Failure::Denied,
                2 => Failure::Cancelled,
                3 => Failure::Invalid,
                4 => Failure::Unsupported,
                5 => Failure::Busy,
                6 => Failure::Storage,
                7 => Failure::ForegroundRequired,
                8 => Failure::Indeterminate,
                9 => Failure::Stale,
                10 => Failure::AccountRequired,
                _ => return Err(AppError::Invalid),
            })
        };
        if !r.is_empty() {
            return Err(AppError::Invalid);
        }
        Ok(Self { request, result })
    }
}
impl Request {
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, AppError> {
        let mut w = Writer::new(out);
        w.bytes(&self.target.0)?;
        w.bytes(&self.invocation.action.to_le_bytes())?;
        w.bytes(self.invocation.payload())?;
        Ok(w.at)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() > REQUEST_BYTES {
            return Err(AppError::Capacity);
        }
        let mut r = bytes;
        let target = AppId(
            take(&mut r, 32)?
                .try_into()
                .map_err(|_| AppError::Invalid)?,
        );
        let action =
            u16::from_le_bytes(take(&mut r, 2)?.try_into().map_err(|_| AppError::Invalid)?);
        Ok(Self {
            target,
            invocation: Invocation::from_payload(action, r)?,
        })
    }
}
fn kind(v: u8) -> Result<Option<ValueKind>, AppError> {
    match v {
        0 => Ok(None),
        1 => Ok(Some(ValueKind::Text)),
        2 => Ok(Some(ValueKind::Integer)),
        3 => Ok(Some(ValueKind::Boolean)),
        _ => Err(AppError::Invalid),
    }
}
fn text<const N: usize>(r: &mut &[u8]) -> Result<Text<N>, AppError> {
    let n = take(r, 1)?[0] as usize;
    Text::new(core::str::from_utf8(take(r, n)?).map_err(|_| AppError::Invalid)?)
}
struct Writer<'a> {
    out: &'a mut [u8],
    at: usize,
}
impl<'a> Writer<'a> {
    fn new(out: &'a mut [u8]) -> Self {
        Self { out, at: 0 }
    }
    fn bytes(&mut self, b: &[u8]) -> Result<(), AppError> {
        let end = self.at.checked_add(b.len()).ok_or(AppError::Capacity)?;
        self.out
            .get_mut(self.at..end)
            .ok_or(AppError::Capacity)?
            .copy_from_slice(b);
        self.at = end;
        Ok(())
    }
    fn byte(&mut self, b: u8) -> Result<(), AppError> {
        self.bytes(&[b])
    }
    fn text<const N: usize>(&mut self, t: Text<N>) -> Result<(), AppError> {
        self.byte(t.as_str().len() as u8)?;
        self.bytes(t.as_str().as_bytes())
    }
}
impl Descriptor {
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, AppError> {
        let mut w = Writer::new(out);
        w.bytes(&self.target.0)?;
        w.text(self.application)?;
        w.bytes(&self.action.to_le_bytes())?;
        w.text(self.key)?;
        w.text(self.title)?;
        w.bytes(&self.permissions.bits().to_le_bytes())?;
        w.byte(u8::from(self.account_required) | (u8::from(self.assistant_allowed) << 1))?;
        w.byte(self.result.map_or(0, |v| v as u8 + 1))?;
        for p in self.parameters {
            w.byte(p.map_or(0, |p| p.kind as u8 + 1))?;
            if let Some(p) = p {
                w.text(p.key)?;
                w.byte(u8::from(p.required))?;
            }
        }
        Ok(w.at)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() > DESCRIPTOR_BYTES {
            return Err(AppError::Capacity);
        }
        let mut r = bytes;
        let target = AppId(
            take(&mut r, 32)?
                .try_into()
                .map_err(|_| AppError::Invalid)?,
        );
        let application = text(&mut r)?;
        let action =
            u16::from_le_bytes(take(&mut r, 2)?.try_into().map_err(|_| AppError::Invalid)?);
        let key = text(&mut r)?;
        let title = text(&mut r)?;
        let permissions = Permissions::from_bits(u32::from_le_bytes(
            take(&mut r, 4)?.try_into().map_err(|_| AppError::Invalid)?,
        ))
        .ok_or(AppError::Invalid)?;
        let flags = take(&mut r, 1)?[0];
        if flags > 3
            || action == 0
            || !valid_key(key.as_str())
            || application.is_empty()
            || title.is_empty()
        {
            return Err(AppError::Invalid);
        }
        let result = kind(take(&mut r, 1)?[0])?;
        let mut parameters = [None; PARAMETER_CAPACITY];
        let mut ended = false;
        for p in &mut parameters {
            if let Some(k) = kind(take(&mut r, 1)?[0])? {
                if ended {
                    return Err(AppError::Invalid);
                }
                let key = text(&mut r)?;
                let required = take(&mut r, 1)?[0];
                if required > 1 || !valid_key(key.as_str()) {
                    return Err(AppError::Invalid);
                }
                *p = Some(Parameter {
                    key,
                    kind: k,
                    required: required != 0,
                });
            } else {
                ended = true;
            }
        }
        if !r.is_empty()
            || parameters.iter().enumerate().any(|(i, p)| {
                p.is_some_and(|p| parameters[..i].iter().flatten().any(|q| p.key == q.key))
            })
            || (result.is_some() && !permissions.contains(crate::Resource::DataShare))
        {
            return Err(AppError::Invalid);
        }
        Ok(Self {
            target,
            application,
            action,
            key,
            title,
            parameters,
            permissions,
            account_required: flags & 1 != 0,
            assistant_allowed: flags & 2 != 0,
            result,
        })
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReviewView {
    pub id: u32,
    pub caller: AppId,
    pub caller_name: Text<48>,
    pub descriptor: Descriptor,
    pub invocation: Invocation,
    pub remembered: bool,
}
impl Drop for ReviewView {
    fn drop(&mut self) {
        self.invocation.clear();
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GrantSummary {
    pub caller: AppId,
    pub target: AppId,
    pub action: u16,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Confirm { request: u32, remember: bool },
    Cancel(u32),
    Revoke(GrantSummary),
}
