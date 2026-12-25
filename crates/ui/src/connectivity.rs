//! Trusted connectivity presentation. Commands carry identities, never secrets.
//! The supervisor owns all transport and persistence work.
use gen_hal::connectivity::{Failure, PeerId, UsbMode, WifiSecurity};

pub use gen_app_contract::connectivity::{
    Command, DefaultService, OperationEvent, Progress, Radio, Request, SecretInput, Stage,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Esim(EsimControl),
    Request(Command),
    Wifi([u8; 6]),
    WifiProfile(gen_hal::connectivity::wifi::ProfileId),
    Bluetooth(PeerId),
    EnterPasskey(PeerId),
    AddNetwork,
    Subscription(gen_app_contract::telephony::SubscriptionId),
    UnlockSim(gen_app_contract::telephony::SubscriptionId),
    JoinNetwork,
    Security,
    Focus(u8),
    Submit,
    Cancel,
    Confirm(Command),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EsimControl {
    Card(u64),
    Install(u64),
    Profile { euicc: u64, profile: u64 },
    Route(gen_app_contract::connectivity::esim::NetworkRoute),
    Operation(u64),
}

/// Local editable fields. Only a zeroizing contract handoff crosses to services.
pub struct Input {
    pub(crate) name: gen_desktop::text::TextBuffer<32>,
    pub(crate) secret: gen_desktop::text::TextBuffer<128>,
    pub(crate) confirmation: gen_desktop::text::TextBuffer<16>,
}
impl Input {
    pub fn name(&self) -> &str {
        self.name.as_str()
    }
    pub fn secret(&self) -> &str {
        self.secret.as_str()
    }
    pub fn confirmation(&self) -> &str {
        self.confirmation.as_str()
    }
    pub(crate) const fn new() -> Self {
        Self {
            name: gen_desktop::text::TextBuffer::new(),
            secret: gen_desktop::text::TextBuffer::new(),
            confirmation: gen_desktop::text::TextBuffer::new(),
        }
    }
}
impl Drop for Input {
    fn drop(&mut self) {
        self.name.clear();
        self.secret.clear();
        self.confirmation.clear();
    }
}

pub fn failure_label(failure: Failure, language: gen_system::locale::Language) -> &'static str {
    let (fr, en) = match failure {
        Failure::Unavailable => ("Matériel indisponible", "Hardware unavailable"),
        Failure::Unsupported => ("Fonction non prise en charge", "Feature unsupported"),
        Failure::Denied => ("Accès interdit", "Access denied"),
        Failure::Invalid => (
            "Vérifiez les informations saisies",
            "Check the entered information",
        ),
        Failure::Busy => (
            "Une opération est déjà en cours",
            "An operation is already running",
        ),
        Failure::Capacity => ("Capacité atteinte", "Capacity reached"),
        Failure::Timeout => ("Délai dépassé. Réessayez.", "Timed out. Try again."),
        Failure::Authentication => ("Authentification refusée", "Authentication rejected"),
        Failure::Disconnected => ("Connexion interrompue", "Connection interrupted"),
        Failure::Transport => ("Erreur de communication", "Transport error"),
        Failure::Cancelled => ("Opération annulée", "Operation cancelled"),
        Failure::Stale => ("L’état a changé. Réessayez.", "State changed. Try again."),
    };
    language.choose(fr, en)
}

pub fn usb_mode_label(mode: UsbMode, language: gen_system::locale::Language) -> &'static str {
    let (fr, en) = match mode {
        UsbMode::ChargeOnly => ("Charge uniquement", "Charge only"),
        UsbMode::SelectedFiles => ("Fichiers sélectionnés", "Selected files"),
        UsbMode::Tethering => ("Partager la connexion", "Share connection"),
        UsbMode::Accessories => ("Accessoires USB", "USB accessories"),
        UsbMode::Developer => ("Développement authentifié", "Authenticated development"),
    };
    language.choose(fr, en)
}

pub fn wifi_security_label(security: WifiSecurity) -> &'static str {
    match security {
        WifiSecurity::Open => "Ouvert / Open",
        WifiSecurity::Wpa2Personal => "WPA2 Personnel",
        WifiSecurity::Wpa3Personal => "WPA3 Personnel",
        WifiSecurity::EnterpriseTls => "Entreprise EAP-TLS",
    }
}
