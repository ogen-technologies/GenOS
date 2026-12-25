pub use gen_app_contract::AppId;
use gen_policy::Resource;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Wifi,
    Bluetooth,
    Location,
    Camera,
    Microphone,
    Usb,
    Lock,
    Motion,
    Contrast,
    Privacy,
    Settings,
    Activity,
    EnergySaver,
}
impl Control {
    pub const ALL: [Self; 13] = [
        Self::Wifi,
        Self::Bluetooth,
        Self::Location,
        Self::Camera,
        Self::Microphone,
        Self::Usb,
        Self::Lock,
        Self::Motion,
        Self::Contrast,
        Self::Privacy,
        Self::Settings,
        Self::Activity,
        Self::EnergySaver,
    ];
    pub const fn name(self) -> &'static str {
        match self {
            Self::Wifi => "Wi-Fi",
            Self::Bluetooth => "Bluetooth",
            Self::Location => "Position",
            Self::Camera => "Caméra",
            Self::Microphone => "Micro",
            Self::Usb => "Données USB",
            Self::Lock => "Verrouillage",
            Self::Motion => "Animations",
            Self::Contrast => "Transparence",
            Self::Privacy => "Confidentialité",
            Self::Settings => "Paramètres",
            Self::Activity => "Journal",
            Self::EnergySaver => "Économie",
        }
    }
    pub const fn resources(self) -> &'static [Resource] {
        match self {
            Self::Wifi => &[Resource::Wifi],
            Self::Bluetooth => &[Resource::Bluetooth],
            Self::Location => &[Resource::LocationApproximate, Resource::LocationPrecise],
            Self::Camera => &[Resource::CameraFront, Resource::CameraRear],
            Self::Microphone => &[Resource::Microphone],
            Self::Usb => &[Resource::Usb],
            _ => &[],
        }
    }
}
