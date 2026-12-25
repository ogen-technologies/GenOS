//! Native two-device rendezvous. The displayed code only locates a proposal;
//! both profile signatures and the target account remain mandatory.
use super::*;
use crate::lifecycle::{DeviceProposal, EnrollmentTrust};
use alloc::boxed::Box;
use gen_app_contract::key_portfolio::{EnrollmentPage, EnrollmentState};
const PREFIX: &[u8] = b"OGEN-CLOUD-PAIRING-1\n";
fn code(value: &str) -> Result<Text<32>, AppError> {
    if value.len() != 32
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(AppError::Invalid);
    }
    Text::new(value)
}
pub struct Proposal {
    device: DeviceProposal,
    address: Text<86>,
    ticket_hash: [u8; 32],
}
impl Proposal {
    pub fn new(device: DeviceProposal, address: &str, ticket: &[u8; 32]) -> Result<Self, AppError> {
        let address = address.to_ascii_lowercase();
        if !valid_address(&address) {
            return Err(AppError::Invalid);
        }
        nonzero(*ticket)?;
        Ok(Self {
            device,
            address: Text::new(&address)?,
            ticket_hash: gen_crypto::digest(ticket),
        })
    }
    pub fn request(&self) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let mut value = self.device.value();
        let object = value.as_object_mut().ok_or(AppError::Invalid)?;
        object.insert("operationId".into(), json!(hex(&self.device.operation)));
        object.insert("ticketHash".into(), json!(hex(&self.ticket_hash)));
        object.insert("address".into(), json!(self.address.as_str()));
        serde_json::to_vec(&value)
            .map(Zeroizing::new)
            .map_err(|_| AppError::Invalid)
    }
    pub fn challenge(
        &self,
        bytes: &[u8],
        audience: &str,
        now: u64,
        epoch: u64,
    ) -> Result<Challenge, AppError> {
        validate_audience(audience)?;
        let value = wallet::response(bytes)?;
        let message = lifecycle::message(&value)?;
        let transcript = lifecycle::transcript(&message, PREFIX)?;
        let id = decode_hex(string(&value, "challengeId")?)?;
        let nonce = decode_hex(string(&value, "nonce")?)?;
        let expires = integer(&value, "expiresAt")?;
        let expected = json!({"schema":"ogen.device.pairing.v1","audience":audience,"address":self.address.as_str(),"operationId":hex(&self.device.operation),"ticketHash":hex(&self.ticket_hash),"deviceId":hex(&self.device.device),"publicKeyDigest":hex(&self.device.device),"receivingPublicDigest":hex(&gen_crypto::digest(&self.device.receiving)),"receivingKeyVersion":1,"label":self.device.label.as_str(),"challengeId":hex(&id),"nonce":hex(&nonce),"expiresAt":expires});
        if transcript != expected
            || string(&value, "audience")? != audience
            || epoch == 0
            || expires <= now
            || expires - now > 120
        {
            return Err(AppError::Authentication);
        }
        Ok(Challenge {
            id,
            message,
            began: now,
            expires,
            epoch,
        })
    }
    pub fn proposed(&self, bytes: &[u8], now: u64) -> Result<EnrollmentPage, AppError> {
        let value = wallet::response(bytes)?;
        let expires = integer(&value, "expiresAt")?;
        if decode_hex(string(&value, "deviceId")?)? != self.device.device
            || expires <= now
            || expires - now > 600
        {
            return Err(AppError::Authentication);
        }
        Ok(EnrollmentPage {
            code: code(string(&value, "code")?)?,
            label: self.device.label,
            address: self.address,
            device: self.device.device,
            receiving_fingerprint: gen_crypto::digest(&self.device.receiving),
            expires_at: expires,
            state: EnrollmentState::AwaitingApproval,
        })
    }
    pub fn status(
        &self,
        bytes: &[u8],
        audience: &str,
        now: u64,
        epoch: u64,
    ) -> Result<Status, AppError> {
        let value = wallet::response(bytes)?;
        if string(&value, "address")? != self.address.as_str()
            || decode_hex(string(&value, "deviceId")?)? != self.device.device
        {
            return Err(AppError::Authentication);
        }
        match string(&value, "state")? {
            "waiting" => Ok(Status::Waiting(Box::new(self.proposed(bytes, now)?))),
            "approved" => {
                let operation = decode_hex(string(&value, "operationId")?)?;
                let account = decode_hex(string(&value, "accountId")?)?;
                let approver = decode_hex(string(&value, "approvingDeviceId")?)?;
                let review = Review::parse(
                    bytes,
                    string(&value, "code")?,
                    operation,
                    EnrollmentTrust {
                        audience,
                        account,
                        approver,
                        now,
                        epoch,
                    },
                )?;
                if review.proposal.device != self.device.device
                    || review.proposal.authentication != self.device.authentication
                    || review.proposal.receiving != self.device.receiving
                    || review.proposal.label != self.device.label
                {
                    return Err(AppError::Authentication);
                }
                let signature = signature(&value, "approvalSignature")?;
                if !gen_crypto::Vault::verify(
                    &review.approving_public,
                    review.message(now, epoch)?,
                    gen_crypto::CLOUD_DEVICE_CONTEXT,
                    &signature,
                )
                .map_err(|_| AppError::Authentication)?
                {
                    return Err(AppError::Authentication);
                }
                Ok(Status::Approved(Box::new(review)))
            }
            "complete" => Ok(Status::Complete(completed_value(
                &value,
                self.device.device,
                self.address.as_str(),
            )?)),
            _ => Err(AppError::Invalid),
        }
    }
}
pub struct Challenge {
    id: [u8; 32],
    message: Zeroizing<Vec<u8>>,
    began: u64,
    expires: u64,
    epoch: u64,
}
impl Challenge {
    pub fn message(&self, now: u64, epoch: u64) -> Result<&[u8], AppError> {
        if epoch != self.epoch || now < self.began || now >= self.expires {
            return Err(AppError::StaleInstance);
        }
        Ok(&self.message)
    }
    pub fn completion(
        &self,
        signature: &mut [u8],
        ticket: &[u8; 32],
        now: u64,
        epoch: u64,
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let result = (|| {
            self.message(now, epoch)?;
            nonzero(*ticket)?;
            if signature.len() != SIGNATURE_BYTES {
                return Err(AppError::Invalid);
            }
            serde_json::to_vec(&json!({"challengeId":hex(&self.id),"signature":Base64::encode_string(signature),"ticket":hex(ticket)})).map(Zeroizing::new).map_err(|_|AppError::Invalid)
        })();
        signature.zeroize();
        result
    }
}
pub fn review_request(
    value: Text<32>,
    operation: [u8; 32],
) -> Result<Zeroizing<Vec<u8>>, AppError> {
    code(value.as_str())?;
    nonzero(operation)?;
    serde_json::to_vec(&json!({"code":value.as_str(),"operationId":hex(&operation)}))
        .map(Zeroizing::new)
        .map_err(|_| AppError::Invalid)
}
pub fn status_request(ticket: &[u8; 32]) -> Result<Zeroizing<Vec<u8>>, AppError> {
    nonzero(*ticket)?;
    serde_json::to_vec(&json!({"ticket":hex(ticket)}))
        .map(Zeroizing::new)
        .map_err(|_| AppError::Invalid)
}
fn signature(value: &Value, name: &str) -> Result<Zeroizing<Vec<u8>>, AppError> {
    let encoded = string(value, name)?;
    if encoded.len() != 4412 {
        return Err(AppError::Invalid);
    }
    let bytes = Base64::decode_vec(encoded).map_err(|_| AppError::Invalid)?;
    if bytes.len() != SIGNATURE_BYTES || Base64::encode_string(&bytes) != encoded {
        return Err(AppError::Invalid);
    }
    Ok(Zeroizing::new(bytes))
}
pub struct Review {
    pub page: EnrollmentPage,
    pub account: [u8; 32],
    pub approver: [u8; 32],
    proposal: DeviceProposal,
    challenge: lifecycle::DeviceChallenge,
    challenge_id: [u8; 32],
    approving_public: Vec<u8>,
}
impl Review {
    pub fn approving_public(&self) -> &[u8] {
        &self.approving_public
    }
    pub fn parse(
        bytes: &[u8],
        expected_code: &str,
        operation: [u8; 32],
        trust: EnrollmentTrust<'_>,
    ) -> Result<Self, AppError> {
        let value = wallet::response(bytes)?;
        let device = value.get("device").ok_or(AppError::Invalid)?;
        let decode_public = |name: &str, size: usize| -> Result<Vec<u8>, AppError> {
            let encoded = string(device, name)?;
            if encoded.len() > 2604 {
                return Err(AppError::Capacity);
            }
            let bytes = Base64::decode_vec(encoded).map_err(|_| AppError::Invalid)?;
            if bytes.len() != size || Base64::encode_string(&bytes) != encoded {
                return Err(AppError::Invalid);
            }
            Ok(bytes)
        };
        let proposal = DeviceProposal::new(
            decode_public("publicKey", 1952)?,
            decode_public("receivingPublic", 1184)?,
            string(device, "label")?,
            operation,
        )?;
        let code = code(string(&value, "code")?)?;
        if code.as_str() != expected_code
            || decode_hex(string(device, "deviceId")?)? != proposal.device
            || decode_hex(string(&value, "deviceId")?)? != proposal.device
            || decode_hex(string(&value, "operationId")?)? != operation
            || decode_hex(string(&value, "accountId")?)? != trust.account
            || decode_hex(string(&value, "approvingDeviceId")?)? != trust.approver
        {
            return Err(AppError::Authentication);
        }
        let encoded = string(&value, "approvingPublic")?;
        if encoded.len() != 2604 {
            return Err(AppError::Invalid);
        }
        let approving_public = Base64::decode_vec(encoded).map_err(|_| AppError::Invalid)?;
        if approving_public.len() != 1952
            || gen_crypto::digest(&approving_public) != trust.approver
            || Base64::encode_string(&approving_public) != encoded
        {
            return Err(AppError::Authentication);
        }
        let address = string(&value, "address")?;
        if !valid_address(address) {
            return Err(AppError::Invalid);
        }
        let challenge = proposal.enrollment_challenge(bytes, trust)?;
        let page = EnrollmentPage {
            code,
            label: proposal.label,
            address: Text::new(address)?,
            device: proposal.device,
            receiving_fingerprint: gen_crypto::digest(&proposal.receiving),
            expires_at: integer(&value, "expiresAt")?,
            state: EnrollmentState::Review,
        };
        Ok(Self {
            page,
            account: decode_hex(string(&value, "accountId")?)?,
            approver: gen_crypto::digest(&approving_public),
            proposal,
            challenge,
            challenge_id: decode_hex(string(&value, "challengeId")?)?,
            approving_public,
        })
    }
    pub fn message(&self, now: u64, epoch: u64) -> Result<&[u8], AppError> {
        self.challenge.message(now, epoch)
    }
    pub fn approval_request(
        &self,
        signature: &mut [u8],
        now: u64,
        epoch: u64,
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let result = (|| {
            self.message(now, epoch)?;
            if signature.len() != SIGNATURE_BYTES {
                return Err(AppError::Invalid);
            }
            serde_json::to_vec(&json!({"code":self.page.code.as_str(),"challengeId":hex(&self.challenge_id),"signature":Base64::encode_string(signature)})).map(Zeroizing::new).map_err(|_|AppError::Invalid)
        })();
        signature.zeroize();
        result
    }
    pub fn completion(
        &self,
        ticket: &[u8; 32],
        signature: &mut [u8],
        now: u64,
        epoch: u64,
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let result = (|| {
            self.message(now, epoch)?;
            nonzero(*ticket)?;
            if signature.len() != SIGNATURE_BYTES {
                return Err(AppError::Invalid);
            }
            serde_json::to_vec(
                &json!({"ticket":hex(ticket),"newSignature":Base64::encode_string(signature)}),
            )
            .map(Zeroizing::new)
            .map_err(|_| AppError::Invalid)
        })();
        signature.zeroize();
        result
    }
}
pub enum Status {
    Waiting(Box<EnrollmentPage>),
    Approved(Box<Review>),
    Complete(Completed),
}
pub struct Completed {
    pub account: gen_system::account::AccountId,
    pub address: Text<86>,
}
fn completed_value(value: &Value, device: [u8; 32], address: &str) -> Result<Completed, AppError> {
    if string(value, "address")? != address || decode_hex(string(value, "deviceId")?)? != device {
        return Err(AppError::Authentication);
    }
    Ok(Completed {
        account: gen_system::account::AccountId(decode_hex(string(value, "accountId")?)?),
        address: Text::new(address)?,
    })
}
pub fn completed(
    bytes: &[u8],
    device: [u8; 32],
    address: &str,
    account: [u8; 32],
) -> Result<Completed, AppError> {
    let out = completed_value(&wallet::response(bytes)?, device, address)?;
    if out.account.0 != account {
        return Err(AppError::Authentication);
    }
    Ok(out)
}
pub fn approved(bytes: &[u8]) -> Result<(), AppError> {
    let value = wallet::response(bytes)?;
    if value.get("approved") != Some(&Value::Bool(true)) || integer(&value, "expiresAt")? == 0 {
        return Err(AppError::Invalid);
    }
    Ok(())
}
