//! Bounded connectivity values shared by presentation and trusted services.
//! No service, HAL, platform or UI dependency belongs in this contract.
use zeroize::Zeroize;
pub mod esim;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Unavailable,
    Unsupported,
    Denied,
    Invalid,
    Busy,
    Capacity,
    Timeout,
    Authentication,
    Disconnected,
    Transport,
    Cancelled,
    Stale,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Operation {
    pub id: u64,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WifiSecurity {
    Open,
    Wpa2Personal,
    Wpa3Personal,
    EnterpriseTls,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PeerId(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PairingResponse {
    Accept,
    Reject,
    Passkey(u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UsbMode {
    ChargeOnly,
    SelectedFiles,
    Tethering,
    Accessories,
    Developer,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProfileId(pub u64);

/// Acknowledgement and terminal outcome are deliberately distinct. The
/// request carries the presentation epoch; operation binds the backend run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperationEvent {
    pub request: Request,
    pub operation: Operation,
    pub stage: Stage,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Accepted,
    Progress(Progress),
    Completed(Result<(), Failure>),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
    Working,
    AwaitingConfirmation,
    WaitingForAddress,
    Persisting,
}

/// One private, fixed-capacity handoff from trusted UI to its service. This is
/// not an application ABI, a rendered input buffer, or a clonable effect.
// Fixed-capacity ownership transfer, already held by the supervisor's Box<Job>.
// Boxing the activation variant would add an allocation on credential dispatch;
// the 608-byte maximum is accounted for once per bounded queued job.
#[allow(clippy::large_enum_variant)]
pub enum SecretInput {
    Connectivity(ConnectivityInput),
    EsimActivation(EsimInput),
}
pub struct ConnectivityInput {
    name: [u8; 32],
    name_len: usize,
    secret: [u8; 128],
    secret_len: usize,
    confirmation: [u8; 16],
    confirmation_len: usize,
}
pub struct EsimInput {
    activation: [u8; esim::ACTIVATION_BYTES],
    activation_len: usize,
    confirmation: [u8; esim::CONFIRMATION_BYTES],
    confirmation_len: usize,
}
impl SecretInput {
    pub fn new(name: &str, secret: &str, confirmation: &str) -> Result<Self, Failure> {
        if name.len() > 32 || secret.len() > 128 || confirmation.len() > 16 {
            return Err(Failure::Capacity);
        }
        let mut value = ConnectivityInput {
            name: [0; 32],
            name_len: name.len(),
            secret: [0; 128],
            secret_len: secret.len(),
            confirmation: [0; 16],
            confirmation_len: confirmation.len(),
        };
        value.name[..name.len()].copy_from_slice(name.as_bytes());
        value.secret[..secret.len()].copy_from_slice(secret.as_bytes());
        value.confirmation[..confirmation.len()].copy_from_slice(confirmation.as_bytes());
        Ok(Self::Connectivity(value))
    }
    pub fn esim(activation: &str, confirmation: &str) -> Result<Self, Failure> {
        if activation.len() > esim::ACTIVATION_BYTES
            || confirmation.len() > esim::CONFIRMATION_BYTES
        {
            return Err(Failure::Capacity);
        }
        let mut value = EsimInput {
            activation: [0; esim::ACTIVATION_BYTES],
            activation_len: activation.len(),
            confirmation: [0; esim::CONFIRMATION_BYTES],
            confirmation_len: confirmation.len(),
        };
        value.activation[..activation.len()].copy_from_slice(activation.as_bytes());
        value.confirmation[..confirmation.len()].copy_from_slice(confirmation.as_bytes());
        Ok(Self::EsimActivation(value))
    }
    pub fn name(&self) -> &str {
        match self {
            Self::Connectivity(v) => {
                core::str::from_utf8(&v.name[..v.name_len]).expect("validated input")
            }
            Self::EsimActivation(_) => "",
        }
    }
    pub fn secret(&self) -> &str {
        match self {
            Self::Connectivity(v) => {
                core::str::from_utf8(&v.secret[..v.secret_len]).expect("validated input")
            }
            Self::EsimActivation(v) => {
                core::str::from_utf8(&v.activation[..v.activation_len]).expect("validated input")
            }
        }
    }
    pub fn confirmation(&self) -> &str {
        match self {
            Self::Connectivity(v) => core::str::from_utf8(&v.confirmation[..v.confirmation_len])
                .expect("validated input"),
            Self::EsimActivation(v) => core::str::from_utf8(&v.confirmation[..v.confirmation_len])
                .expect("validated input"),
        }
    }
}
impl Drop for ConnectivityInput {
    fn drop(&mut self) {
        self.name.zeroize();
        self.name_len.zeroize();
        self.secret.zeroize();
        self.secret_len.zeroize();
        self.confirmation.zeroize();
        self.confirmation_len.zeroize();
    }
}
impl Drop for EsimInput {
    fn drop(&mut self) {
        self.activation.zeroize();
        self.activation_len.zeroize();
        self.confirmation.zeroize();
        self.confirmation_len.zeroize();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Radio {
    Wifi,
    Bluetooth,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DefaultService {
    Voice,
    Sms,
    Data,
}

/// Requests are tied to both the private presentation epoch and backend epoch.
/// A later list refresh must not change which peer a user selected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub id: u64,
    pub epoch: u64,
    pub generation: u64,
    pub command: Command,
}
/// Identity-only action. The service rechecks live call, SIM and policy before
/// dispatch; carrying a value never grants access to the microphone or modem.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CallRequest {
    pub id: u64,
    pub modem_epoch: u64,
    pub subscription: crate::telephony::SubscriptionId,
    pub call: crate::telephony::CallId,
    pub action: crate::telephony::CallAction,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Esim(esim::Command),
    Refresh,
    RecoverCellular,
    SetCellularRadio {
        id: crate::telephony::SubscriptionId,
        enabled: bool,
    },
    UnlockSim {
        id: crate::telephony::SubscriptionId,
        puk: bool,
    },
    SetCellularDefault {
        id: crate::telephony::SubscriptionId,
        kind: DefaultService,
    },
    SetEnabled(Radio, bool),
    Scan(Radio),
    JoinWifi {
        bssid: Option<[u8; 6]>,
        security: WifiSecurity,
    },
    DisconnectWifi,
    JoinSavedWifi(ProfileId),
    ForgetWifi(ProfileId),
    WifiAutoConnect(ProfileId, bool),
    BluetoothPasskey {
        peer: PeerId,
        challenge: u64,
    },
    ConnectBluetooth(PeerId),
    PairBluetooth(PeerId),
    ConfirmBluetooth {
        peer: PeerId,
        challenge: u64,
        response: PairingResponse,
    },
    DisconnectBluetooth(PeerId),
    ForgetBluetooth(PeerId),
    SetUsbMode {
        attachment: u64,
        mode: UsbMode,
    },
}
