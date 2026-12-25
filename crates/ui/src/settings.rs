//! Static settings catalogue. Routes, discovery and rows share one declaration.
//! Metadata is public; values come from the authoritative system projections.
use crate::{Action, Screen, icons::Icon};
use gen_desktop::appearance::{ColorTarget as C, Theme};
use gen_system::{
    locale::{KeyboardLayout, Language},
    power::AutoLock,
    time::TimeZone,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SettingsPage {
    Connections,
    Wifi,
    Bluetooth,
    Cellular,
    Usb,
    General,
    Language,
    Keyboard,
    DateTime,
    TimeZone,
    Storage,
    About,
    Display,
    Graphics,
    Navigation,
    Glass,
    Wallpaper,
    Color,
    Accessibility,
    Handedness,
    Battery,
    Security,
    AutoLock,
    Privacy,
    Applications,
    WidgetData,
    KeyPortfolio,
    Assistant,
}
impl SettingsPage {
    pub const ALL: [Self; 28] = [
        Self::Connections,
        Self::Wifi,
        Self::Bluetooth,
        Self::Cellular,
        Self::Usb,
        Self::General,
        Self::Language,
        Self::Keyboard,
        Self::DateTime,
        Self::TimeZone,
        Self::Storage,
        Self::About,
        Self::Display,
        Self::Graphics,
        Self::Navigation,
        Self::Glass,
        Self::Wallpaper,
        Self::Color,
        Self::Accessibility,
        Self::Handedness,
        Self::Battery,
        Self::Security,
        Self::AutoLock,
        Self::Privacy,
        Self::Applications,
        Self::WidgetData,
        Self::KeyPortfolio,
        Self::Assistant,
    ];
    pub fn title(self, language: Language) -> &'static str {
        let (fr, en) = match self {
            Self::Connections => ("Connexions", "Connections"),
            Self::Wifi => ("Wi-Fi", "Wi-Fi"),
            Self::Bluetooth => ("Bluetooth", "Bluetooth"),
            Self::Cellular => ("Réseau mobile", "Cellular"),
            Self::Usb => ("Connexion USB", "USB connection"),
            Self::General => ("Général", "General"),
            Self::Language => ("Langue du système", "System language"),
            Self::Keyboard => ("Clavier", "Keyboard"),
            Self::DateTime => ("Date et heure", "Date & time"),
            Self::TimeZone => ("Fuseau horaire", "Time zone"),
            Self::Storage => ("Stockage et données", "Storage & data"),
            Self::About => ("Informations", "About"),
            Self::Display => ("Affichage et luminosité", "Display & brightness"),
            Self::Graphics => ("Qualité graphique", "Graphics quality"),
            Self::Navigation => ("Animations de navigation", "Navigation animations"),
            Self::Glass => ("Effets de verre", "Glass effects"),
            Self::Wallpaper => ("Fond et couleurs", "Wallpaper & colours"),
            Self::Color => ("Couleur", "Colour"),
            Self::Accessibility => ("Accessibilité", "Accessibility"),
            Self::Handedness => ("Main préférée", "Preferred hand"),
            Self::Battery => ("Batterie", "Battery"),
            Self::Security => ("Verrouillage et sécurité", "Lock & security"),
            Self::AutoLock => ("Verrouillage automatique", "Auto-lock"),
            Self::Privacy => ("Confidentialité", "Privacy"),
            Self::Applications => ("Applications", "Apps"),
            Self::WidgetData => ("Données des widgets", "Widget data"),
            Self::KeyPortfolio => ("Portefeuille de clés", "Key portfolio"),
            Self::Assistant => ("Assistant", "Assistant"),
        };
        language.choose(fr, en)
    }
    pub fn screen(self) -> Screen {
        Screen::Setting(self)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SystemPreference {
    Language(Language),
    Keyboard(KeyboardLayout),
    TimeZone(TimeZone),
    Hour24(bool),
    ReducedMotion(bool),
    HighContrast(bool),
    AutoLock(AutoLock),
    Graphics(gen_system::graphics::Mode),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slider {
    Brightness,
    Refraction,
    Transparency,
    GlassBorder,
    Concentration,
    Red,
    Green,
    Blue,
}
impl Slider {
    pub const ALL: [Self; 8] = [
        Self::Brightness,
        Self::Refraction,
        Self::Transparency,
        Self::GlassBorder,
        Self::Concentration,
        Self::Red,
        Self::Green,
        Self::Blue,
    ];
    pub const fn key(self) -> &'static str {
        match self {
            Self::Brightness => "brightness",
            Self::Refraction => "glass.strength",
            Self::Transparency => "glass.transparency",
            Self::GlassBorder => "glass.border",
            Self::Concentration => "glass.concentration",
            Self::Red => "color.red",
            Self::Green => "color.green",
            Self::Blue => "color.blue",
        }
    }
    pub const fn maximum(self) -> u8 {
        match self {
            Self::GlassBorder => 4,
            Self::Red | Self::Green | Self::Blue => 255,
            _ => 100,
        }
    }
}
#[derive(Clone, Copy)]
pub(crate) enum Toggle {
    TerminalStartup,
    Motion,
    Contrast,
    Clock,
    AssistantEnabled,
    AssistantVoice,
    Resource(gen_policy::Resource),
}
#[derive(Clone, Copy)]
pub(crate) enum Value {
    None,
    Language,
    Keyboard,
    TimeZone,
    Clock,
    Graphics,
    Animation,
    Refraction,
    Theme,
    Hand,
    AutoLock,
    Credential,
    Storage,
    AppCount,
    Fields,
    Battery,
    Voltage,
    Power,
    Time,
    Resolution,
    Version,
    Transport,
    Account,
    Assistant,
}
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Preview,
    Color(gen_desktop::appearance::ColorTarget),
    Link(Action),
    Toggle(Toggle),
    Choice(Action),
    Slider(Slider),
    Info,
    Account,
}
pub(crate) struct Entry {
    pub key: &'static str,
    pub page: Option<SettingsPage>,
    pub title: (&'static str, &'static str),
    pub group: (&'static str, &'static str),
    pub tags: &'static str,
    pub icon: Icon,
    pub value: Value,
    pub kind: Kind,
}
impl Entry {
    pub(crate) fn destination(&self) -> Option<Screen> {
        match self.kind {
            Kind::Link(Action::Navigate(screen)) => Some(screen),
            Kind::Color(_) => Some(Screen::Setting(SettingsPage::Color)),
            _ => None,
        }
    }
    pub const fn searchable(&self) -> bool {
        // A preview is not a setting. RGB channels require a selected colour;
        // discovery exposes each named colour instead of an ambiguous channel.
        !matches!(
            self.kind,
            Kind::Preview | Kind::Slider(Slider::Red | Slider::Green | Slider::Blue)
        )
    }
    pub fn name(&self, language: Language) -> &'static str {
        language.choose(self.title.0, self.title.1)
    }
}
use crate::navigation::Animation;
use Kind as K;
use SettingsPage as P;
use Toggle as T;
use Value as V;
use gen_policy::Resource as R;
use gen_system::graphics::Mode;
macro_rules! row {
    ($key:literal,$page:expr,$fr:literal,$en:literal,$group:expr,$tags:literal,$icon:ident,$value:ident,$kind:expr) => {
        Entry {
            key: $key,
            page: $page,
            title: ($fr, $en),
            group: $group,
            tags: $tags,
            icon: Icon::$icon,
            value: V::$value,
            kind: $kind,
        }
    };
}
const DEVICE: (&str, &str) = ("Appareil", "Device");
const PROTECTION: (&str, &str) = ("Protection", "Protection");
const ECOSYSTEM: (&str, &str) = ("Écosystème", "Ecosystem");
const NONE: (&str, &str) = ("", "");
pub(crate) static ENTRIES: &[Entry] = &[
    row!(
        "account",
        None,
        "Votre espace OGEN",
        "Your OGEN space",
        NONE,
        "compte account cloud g-cloud profil connexion session",
        People,
        Account,
        K::Account
    ),
    row!(
        "connections",
        None,
        "Connexions",
        "Connections",
        DEVICE,
        "reseau network wifi bluetooth usb mobile",
        Wifi,
        None,
        K::Link(Action::Navigate(Screen::Setting(P::Connections)))
    ),
    row!(
        "general",
        None,
        "Général",
        "General",
        DEVICE,
        "langue language clavier keyboard date heure timezone stockage storage informations about",
        Settings,
        None,
        K::Link(Action::Navigate(Screen::Setting(P::General)))
    ),
    row!(
        "display",
        None,
        "Affichage et luminosité",
        "Display & brightness",
        DEVICE,
        "ecran screen brightness luminosite graphique glass blur",
        Sun,
        Graphics,
        K::Link(Action::Navigate(Screen::Setting(P::Display)))
    ),
    row!(
        "accessibility",
        None,
        "Accessibilité",
        "Accessibility",
        DEVICE,
        "accessibility contraste contrast mouvement animation main gauche left",
        People,
        None,
        K::Link(Action::Navigate(Screen::Setting(P::Accessibility)))
    ),
    row!(
        "battery",
        None,
        "Batterie",
        "Battery",
        DEVICE,
        "batterie battery energie power charge",
        Activity,
        Battery,
        K::Link(Action::Navigate(Screen::Setting(P::Battery)))
    ),
    row!(
        "security",
        None,
        "Verrouillage et sécurité",
        "Lock & security",
        PROTECTION,
        "securite security schema pattern code coffre vault recovery recuperation",
        Lock,
        Credential,
        K::Link(Action::Navigate(Screen::Setting(P::Security)))
    ),
    row!(
        "privacy",
        None,
        "Confidentialité",
        "Privacy",
        PROTECTION,
        "privacy droits autorisations permissions camera micro gps localisation",
        Shield,
        None,
        K::Link(Action::Navigate(Screen::Setting(P::Privacy)))
    ),
    row!(
        "key-portfolio",
        None,
        "Portefeuille de clés",
        "Key portfolio",
        PROTECTION,
        "cles keys portefeuille wallet cloud chiffrement cryptography rotation audit",
        Shield,
        None,
        K::Link(Action::Navigate(Screen::Setting(P::KeyPortfolio)))
    ),
    row!(
        "applications",
        None,
        "Applications",
        "Apps",
        ECOSYSTEM,
        "apps applications installees installed desinstaller uninstall",
        Grid,
        AppCount,
        K::Link(Action::Navigate(Screen::Setting(P::Applications)))
    ),
    row!(
        "widgets",
        None,
        "Données des widgets",
        "Widget data",
        ECOSYSTEM,
        "widget donnees data partager partage supervision",
        Share,
        Fields,
        K::Link(Action::Navigate(Screen::Setting(P::WidgetData)))
    ),
    row!(
        "wifi",
        Some(P::Connections),
        "Wi-Fi",
        "Wi-Fi",
        NONE,
        "wifi wireless sans fil reseau",
        Wifi,
        None,
        K::Link(Action::Navigate(Screen::Setting(P::Wifi)))
    ),
    row!(
        "bluetooth",
        Some(P::Connections),
        "Bluetooth",
        "Bluetooth",
        NONE,
        "bluetooth appareils pairing",
        Bluetooth,
        None,
        K::Link(Action::Navigate(Screen::Setting(P::Bluetooth)))
    ),
    row!(
        "cellular",
        Some(P::Connections),
        "Réseau mobile",
        "Cellular",
        NONE,
        "sim cellular mobile data donnees",
        Wifi,
        None,
        K::Link(Action::Navigate(Screen::Setting(P::Cellular)))
    ),
    row!(
        "usb",
        Some(P::Connections),
        "Connexion USB",
        "USB connection",
        NONE,
        "usb cable transfert transfer",
        Usb,
        None,
        K::Link(Action::Navigate(Screen::Setting(P::Usb)))
    ),
    row!(
        "wifi.allowed",
        Some(P::Wifi),
        "Autoriser le Wi-Fi",
        "Allow Wi-Fi",
        NONE,
        "wifi coupure kill switch",
        Wifi,
        None,
        K::Toggle(T::Resource(R::Wifi))
    ),
    row!(
        "wifi.transport",
        Some(P::Wifi),
        "Connexion aux réseaux",
        "Network connection",
        NONE,
        "",
        Wifi,
        Transport,
        K::Info
    ),
    row!(
        "bluetooth.allowed",
        Some(P::Bluetooth),
        "Autoriser le Bluetooth",
        "Allow Bluetooth",
        NONE,
        "bluetooth droits",
        Bluetooth,
        None,
        K::Toggle(T::Resource(R::Bluetooth))
    ),
    row!(
        "bluetooth.transport",
        Some(P::Bluetooth),
        "Appairage des appareils",
        "Device pairing",
        NONE,
        "",
        Bluetooth,
        Transport,
        K::Info
    ),
    row!(
        "cellular.allowed",
        Some(P::Cellular),
        "Autoriser le réseau mobile",
        "Allow cellular",
        NONE,
        "cellular sim",
        Wifi,
        None,
        K::Toggle(T::Resource(R::Cellular))
    ),
    row!(
        "cellular.transport",
        Some(P::Cellular),
        "Service mobile",
        "Cellular service",
        NONE,
        "",
        Wifi,
        Transport,
        K::Info
    ),
    row!(
        "usb.allowed",
        Some(P::Usb),
        "Autoriser les données USB",
        "Allow USB data",
        NONE,
        "usb transfert transfer",
        Usb,
        None,
        K::Toggle(T::Resource(R::Usb))
    ),
    row!(
        "usb.power",
        Some(P::Usb),
        "Alimentation externe",
        "External power",
        NONE,
        "charge charging cable",
        Sun,
        Power,
        K::Info
    ),
    row!(
        "assistant",
        Some(P::General),
        "Assistant",
        "Assistant",
        NONE,
        "assistant vocal voix ai local modele microphone",
        Star,
        Assistant,
        K::Link(Action::Navigate(Screen::Setting(P::Assistant)))
    ),
    row!(
        "assistant.enabled",
        Some(P::Assistant),
        "Activer l’assistant",
        "Enable assistant",
        NONE,
        "assistant enabled local",
        Star,
        None,
        K::Toggle(T::AssistantEnabled)
    ),
    row!(
        "assistant.voice",
        Some(P::Assistant),
        "Utiliser la voix",
        "Use voice input",
        NONE,
        "assistant voice microphone consentement permission",
        Mic,
        None,
        K::Toggle(T::AssistantVoice)
    ),
    row!(
        "assistant.status",
        Some(P::Assistant),
        "Disponibilité",
        "Availability",
        NONE,
        "assistant modele execution ressources",
        Shield,
        Assistant,
        K::Info
    ),
    row!(
        "assistant.intent",
        Some(P::Assistant),
        "Décrire une intention",
        "Describe an intention",
        NONE,
        "assistant intention local texte",
        Star,
        None,
        K::Link(Action::AssistantIntent(
            crate::AssistantIntentControl::Open(gen_system::assistant::intent::Source::Home)
        ))
    ),
    row!(
        "language",
        Some(P::General),
        "Langue du système",
        "System language",
        NONE,
        "francais french anglais english langue language",
        Compass,
        Language,
        K::Link(Action::Navigate(Screen::Setting(P::Language)))
    ),
    row!(
        "keyboard",
        Some(P::General),
        "Clavier",
        "Keyboard",
        NONE,
        "azerty qwerty clavier keyboard saisie",
        Grid,
        Keyboard,
        K::Link(Action::Navigate(Screen::Setting(P::Keyboard)))
    ),
    row!(
        "date",
        Some(P::General),
        "Date et heure",
        "Date & time",
        NONE,
        "heure date time timezone fuseau",
        Activity,
        TimeZone,
        K::Link(Action::Navigate(Screen::Setting(P::DateTime)))
    ),
    row!(
        "terminal.startup",
        Some(P::General),
        "Terminal après déverrouillage",
        "Terminal after unlock",
        NONE,
        "terminal console demarrage plein ecran bureau startup",
        Terminal,
        None,
        K::Toggle(T::TerminalStartup)
    ),
    row!(
        "storage",
        Some(P::General),
        "Stockage et données",
        "Storage & data",
        NONE,
        "stockage storage donnees data espace",
        Folder,
        Storage,
        K::Link(Action::Navigate(Screen::Setting(P::Storage)))
    ),
    row!(
        "about",
        Some(P::General),
        "Informations",
        "About",
        NONE,
        "version ogen resolution ecran informations about",
        Settings,
        Version,
        K::Link(Action::Navigate(Screen::Setting(P::About)))
    ),
    row!(
        "language.fr",
        Some(P::Language),
        "Français",
        "French",
        NONE,
        "",
        Compass,
        None,
        K::Choice(Action::SystemPreference(SystemPreference::Language(
            Language::French
        )))
    ),
    row!(
        "language.en",
        Some(P::Language),
        "English",
        "English",
        NONE,
        "",
        Compass,
        None,
        K::Choice(Action::SystemPreference(SystemPreference::Language(
            Language::English
        )))
    ),
    row!(
        "keyboard.azerty",
        Some(P::Keyboard),
        "AZERTY",
        "AZERTY",
        NONE,
        "",
        Grid,
        None,
        K::Choice(Action::SystemPreference(SystemPreference::Keyboard(
            KeyboardLayout::Azerty
        )))
    ),
    row!(
        "keyboard.qwerty",
        Some(P::Keyboard),
        "QWERTY",
        "QWERTY",
        NONE,
        "",
        Grid,
        None,
        K::Choice(Action::SystemPreference(SystemPreference::Keyboard(
            KeyboardLayout::Qwerty
        )))
    ),
    row!(
        "time.current",
        Some(P::DateTime),
        "Heure locale",
        "Local time",
        NONE,
        "",
        Activity,
        Time,
        K::Info
    ),
    row!(
        "timezone",
        Some(P::DateTime),
        "Fuseau horaire",
        "Time zone",
        NONE,
        "iana paris london new york timezone fuseau horaire",
        Compass,
        TimeZone,
        K::Link(Action::Navigate(Screen::Setting(P::TimeZone)))
    ),
    row!(
        "time.24",
        Some(P::DateTime),
        "Format 24 heures",
        "24-hour time",
        NONE,
        "12 24 am pm format heure",
        Activity,
        Clock,
        K::Toggle(T::Clock)
    ),
    row!(
        "storage.protection",
        Some(P::Storage),
        "Protection des données",
        "Data protection",
        NONE,
        "chiffrement encryption prive private coffre",
        Shield,
        Storage,
        K::Info
    ),
    row!(
        "storage.apps",
        Some(P::Storage),
        "Gérer les applications",
        "Manage apps",
        NONE,
        "",
        Grid,
        AppCount,
        K::Link(Action::Navigate(Screen::Setting(P::Applications)))
    ),
    row!(
        "storage.widgets",
        Some(P::Storage),
        "Partage vers les widgets",
        "Widget sharing",
        NONE,
        "",
        Share,
        Fields,
        K::Link(Action::Navigate(Screen::Setting(P::WidgetData)))
    ),
    row!(
        "about.version",
        Some(P::About),
        "Version de l’interface",
        "System UI version",
        NONE,
        "version build",
        Settings,
        Version,
        K::Info
    ),
    row!(
        "about.display",
        Some(P::About),
        "Canevas de l’interface",
        "Interface canvas",
        NONE,
        "resolution definition ecran screen",
        Sun,
        Resolution,
        K::Info
    ),
    row!(
        "about.diagnostics",
        Some(P::About),
        "Diagnostics de l’appareil",
        "Device diagnostics",
        NONE,
        "cpu rendu transfert horloge rtc diagnostics",
        Activity,
        None,
        K::Link(Action::Navigate(Screen::DeviceInfo))
    ),
    row!(
        "brightness",
        Some(P::Display),
        "Luminosité",
        "Brightness",
        NONE,
        "luminosite brightness ecran screen",
        Sun,
        None,
        K::Slider(Slider::Brightness)
    ),
    row!(
        "graphics",
        Some(P::Display),
        "Qualité graphique",
        "Graphics quality",
        NONE,
        "performance low maximum equilibre balanced profil",
        Activity,
        Graphics,
        K::Link(Action::Navigate(Screen::Setting(P::Graphics)))
    ),
    row!(
        "glass",
        Some(P::Display),
        "Effets de verre",
        "Glass effects",
        NONE,
        "refraction reflet blur glass verre",
        Sun,
        Refraction,
        K::Link(Action::Navigate(Screen::Setting(P::Glass)))
    ),
    row!(
        "navigation",
        Some(P::Display),
        "Animations de navigation",
        "Navigation animations",
        NONE,
        "slide glissement fondu fade transition",
        Motion,
        Animation,
        K::Link(Action::Navigate(Screen::Setting(P::Navigation)))
    ),
    row!(
        "wallpaper",
        Some(P::Display),
        "Fond et couleurs",
        "Wallpaper & colours",
        NONE,
        "theme personnalisation couleurs color wallpaper fond orbes",
        Sun,
        Theme,
        K::Link(Action::Navigate(Screen::Setting(P::Wallpaper)))
    ),
    row!(
        "graphics.max",
        Some(P::Graphics),
        "Maximum",
        "Maximum",
        NONE,
        "",
        Sun,
        None,
        K::Choice(Action::SystemPreference(SystemPreference::Graphics(
            Mode::Maximum
        )))
    ),
    row!(
        "graphics.balanced",
        Some(P::Graphics),
        "Équilibré",
        "Balanced",
        NONE,
        "",
        Activity,
        None,
        K::Choice(Action::SystemPreference(SystemPreference::Graphics(
            Mode::Balanced
        )))
    ),
    row!(
        "graphics.low",
        Some(P::Graphics),
        "Économe",
        "Low",
        NONE,
        "",
        Leaf,
        None,
        K::Choice(Action::SystemPreference(SystemPreference::Graphics(
            Mode::Low
        )))
    ),
    row!(
        "navigation.slide",
        Some(P::Navigation),
        "Glissement",
        "Slide",
        NONE,
        "",
        Arrow,
        None,
        K::Choice(Action::NavigationAnimation(Animation::Slide))
    ),
    row!(
        "navigation.fade",
        Some(P::Navigation),
        "Fondu",
        "Fade",
        NONE,
        "",
        Motion,
        None,
        K::Choice(Action::NavigationAnimation(Animation::Fade))
    ),
    row!(
        "navigation.none",
        Some(P::Navigation),
        "Aucune",
        "None",
        NONE,
        "",
        Check,
        None,
        K::Choice(Action::NavigationAnimation(Animation::None))
    ),
    row!(
        "glass.preview",
        Some(P::Glass),
        "Aperçu du verre",
        "Glass preview",
        NONE,
        "",
        Sun,
        None,
        K::Preview
    ),
    row!(
        "glass.strength",
        Some(P::Glass),
        "Réfraction du verre",
        "Glass refraction",
        NONE,
        "intensite reflet refraction glass",
        Sun,
        None,
        K::Slider(Slider::Refraction)
    ),
    row!(
        "glass.transparency",
        Some(P::Glass),
        "Transparence",
        "Transparency",
        NONE,
        "opacite transparent opacity verre",
        Sun,
        None,
        K::Slider(Slider::Transparency)
    ),
    row!(
        "glass.concentration",
        Some(P::Glass),
        "Concentration optique",
        "Optical concentration",
        NONE,
        "bulle diamant biseau courbure bubble diamond bevel concentration verre",
        Sun,
        None,
        K::Slider(Slider::Concentration)
    ),
    row!(
        "glass.border",
        Some(P::Glass),
        "Épaisseur du contour",
        "Outline width",
        NONE,
        "contour largeur bordure rim border",
        Sun,
        None,
        K::Slider(Slider::GlassBorder)
    ),
    row!(
        "glass.tint",
        Some(P::Glass),
        "Teinte du verre",
        "Glass tint",
        NONE,
        "couleur teinte tint glass",
        Sun,
        None,
        K::Color(C::Glass)
    ),
    row!(
        "glass.tint.auto",
        Some(P::Glass),
        "Teinte neutre OGEN",
        "OGEN neutral tint",
        NONE,
        "",
        Check,
        None,
        K::Choice(Action::GlassTintAutomatic)
    ),
    row!(
        "glass.flat",
        Some(P::Glass),
        "Plat",
        "Flat",
        NONE,
        "",
        Sun,
        None,
        K::Choice(Action::Refraction(0))
    ),
    row!(
        "glass.soft",
        Some(P::Glass),
        "Doux",
        "Soft",
        NONE,
        "",
        Sun,
        None,
        K::Choice(Action::Refraction(45))
    ),
    row!(
        "glass.intense",
        Some(P::Glass),
        "Intense",
        "Intense",
        NONE,
        "",
        Sun,
        None,
        K::Choice(Action::Refraction(90))
    ),
    row!(
        "glass.reset",
        Some(P::Glass),
        "Restaurer le verre OGEN",
        "Reset OGEN glass",
        NONE,
        "defaut restaurer reset default verre",
        Refresh,
        None,
        K::Choice(Action::ResetGlass)
    ),
    row!(
        "wallpaper.preview",
        Some(P::Wallpaper),
        "Aperçu",
        "Preview",
        NONE,
        "",
        Sun,
        None,
        K::Preview
    ),
    row!(
        "theme.ogen",
        Some(P::Wallpaper),
        "OGEN",
        "OGEN",
        ("Thèmes", "Themes"),
        "theme original defaut default",
        Sun,
        None,
        K::Choice(Action::AppearanceTheme(Theme::Ogen))
    ),
    row!(
        "theme.ocean",
        Some(P::Wallpaper),
        "Océan",
        "Ocean",
        ("Thèmes", "Themes"),
        "theme bleu blue",
        Sun,
        None,
        K::Choice(Action::AppearanceTheme(Theme::Ocean))
    ),
    row!(
        "theme.dawn",
        Some(P::Wallpaper),
        "Aube",
        "Dawn",
        ("Thèmes", "Themes"),
        "theme rose pink",
        Sun,
        None,
        K::Choice(Action::AppearanceTheme(Theme::Dawn))
    ),
    row!(
        "theme.aurora",
        Some(P::Wallpaper),
        "Aurore",
        "Aurora",
        ("Thèmes", "Themes"),
        "theme vert green",
        Sun,
        None,
        K::Choice(Action::AppearanceTheme(Theme::Aurora))
    ),
    row!(
        "wallpaper.top",
        Some(P::Wallpaper),
        "Fond supérieur",
        "Upper background",
        ("Personnaliser", "Customise"),
        "couleur color fond haut",
        Sun,
        None,
        K::Color(C::Top)
    ),
    row!(
        "wallpaper.bottom",
        Some(P::Wallpaper),
        "Fond inférieur",
        "Lower background",
        ("Personnaliser", "Customise"),
        "couleur color fond bas",
        Sun,
        None,
        K::Color(C::Bottom)
    ),
    row!(
        "wallpaper.orb1",
        Some(P::Wallpaper),
        "Orbe 1",
        "Orb 1",
        ("Personnaliser", "Customise"),
        "couleur color orbe",
        Sun,
        None,
        K::Color(C::OrbOne)
    ),
    row!(
        "wallpaper.orb2",
        Some(P::Wallpaper),
        "Orbe 2",
        "Orb 2",
        ("Personnaliser", "Customise"),
        "couleur color orbe",
        Sun,
        None,
        K::Color(C::OrbTwo)
    ),
    row!(
        "wallpaper.orb3",
        Some(P::Wallpaper),
        "Orbe 3",
        "Orb 3",
        ("Personnaliser", "Customise"),
        "couleur color orbe",
        Sun,
        None,
        K::Color(C::OrbThree)
    ),
    row!(
        "wallpaper.strands",
        Some(P::Wallpaper),
        "Lignes de lumière",
        "Light strands",
        ("Détails", "Details"),
        "couleur color lignes strands",
        Sun,
        None,
        K::Color(C::Strands)
    ),
    row!(
        "wallpaper.grain",
        Some(P::Wallpaper),
        "Grain lumineux",
        "Light grain",
        ("Détails", "Details"),
        "couleur color grain",
        Sun,
        None,
        K::Color(C::Grain)
    ),
    row!(
        "color.preview",
        Some(P::Color),
        "Aperçu",
        "Preview",
        NONE,
        "",
        Sun,
        None,
        K::Preview
    ),
    row!(
        "color.red",
        Some(P::Color),
        "Rouge",
        "Red",
        NONE,
        "rgb color couleur rouge red",
        Sun,
        None,
        K::Slider(Slider::Red)
    ),
    row!(
        "color.green",
        Some(P::Color),
        "Vert",
        "Green",
        NONE,
        "rgb color couleur vert green",
        Sun,
        None,
        K::Slider(Slider::Green)
    ),
    row!(
        "color.blue",
        Some(P::Color),
        "Bleu",
        "Blue",
        NONE,
        "rgb color couleur bleu blue",
        Sun,
        None,
        K::Slider(Slider::Blue)
    ),
    row!(
        "motion.reduce",
        Some(P::Accessibility),
        "Réduire les animations",
        "Reduce motion",
        NONE,
        "reduire animations mouvement accessibility motion",
        Motion,
        None,
        K::Toggle(T::Motion)
    ),
    row!(
        "contrast",
        Some(P::Accessibility),
        "Renforcer le contraste",
        "Increase contrast",
        NONE,
        "lisibilite contraste contrast transparence",
        Sun,
        None,
        K::Toggle(T::Contrast)
    ),
    row!(
        "hand",
        Some(P::Accessibility),
        "Main préférée",
        "Preferred hand",
        NONE,
        "gaucher droitier left right handedness",
        People,
        Hand,
        K::Link(Action::Navigate(Screen::Setting(P::Handedness)))
    ),
    row!(
        "hand.right",
        Some(P::Handedness),
        "Droite",
        "Right",
        NONE,
        "",
        People,
        None,
        K::Choice(Action::Handedness(gen_desktop::Handedness::Right))
    ),
    row!(
        "hand.left",
        Some(P::Handedness),
        "Gauche",
        "Left",
        NONE,
        "",
        People,
        None,
        K::Choice(Action::Handedness(gen_desktop::Handedness::Left))
    ),
    row!(
        "battery.level",
        Some(P::Battery),
        "Niveau de batterie",
        "Battery level",
        NONE,
        "",
        Activity,
        Battery,
        K::Info
    ),
    row!(
        "battery.power",
        Some(P::Battery),
        "Alimentation",
        "Power source",
        NONE,
        "",
        Usb,
        Power,
        K::Info
    ),
    row!(
        "battery.voltage",
        Some(P::Battery),
        "Tension mesurée",
        "Measured voltage",
        NONE,
        "tension voltage mv batterie",
        Activity,
        Voltage,
        K::Info
    ),
    row!(
        "battery.graphics",
        Some(P::Battery),
        "Qualité graphique",
        "Graphics quality",
        NONE,
        "",
        Leaf,
        Graphics,
        K::Link(Action::Navigate(Screen::Setting(P::Graphics)))
    ),
    row!(
        "battery.lock",
        Some(P::Battery),
        "Verrouillage automatique",
        "Auto-lock",
        NONE,
        "",
        Lock,
        AutoLock,
        K::Link(Action::Navigate(Screen::Setting(P::AutoLock)))
    ),
    row!(
        "security.credential",
        Some(P::Security),
        "Schéma et récupération",
        "Pattern & recovery",
        NONE,
        "schema pattern secret code recovery recuperation",
        Shield,
        Credential,
        K::Link(Action::SystemSecurity)
    ),
    row!(
        "security.auto",
        Some(P::Security),
        "Verrouillage automatique",
        "Auto-lock",
        NONE,
        "veille verrouillage delai automatic screen lock",
        Lock,
        AutoLock,
        K::Link(Action::Navigate(Screen::Setting(P::AutoLock)))
    ),
    row!(
        "security.protection",
        Some(P::Security),
        "Protection des données",
        "Data protection",
        NONE,
        "",
        Shield,
        Storage,
        K::Info
    ),
    row!(
        "security.lock",
        Some(P::Security),
        "Verrouiller maintenant",
        "Lock now",
        NONE,
        "",
        Lock,
        None,
        K::Link(Action::Lock(true))
    ),
    row!(
        "security.power",
        Some(P::Security),
        "Éteindre ou redémarrer",
        "Shut down or restart",
        NONE,
        "eteindre arreter redemarrer shutdown restart",
        Power,
        None,
        K::Link(Action::PowerMenu)
    ),
    row!(
        "lock.30",
        Some(P::AutoLock),
        "30 secondes",
        "30 seconds",
        NONE,
        "",
        Lock,
        None,
        K::Choice(Action::SystemPreference(SystemPreference::AutoLock(
            AutoLock::Seconds30
        )))
    ),
    row!(
        "lock.60",
        Some(P::AutoLock),
        "1 minute",
        "1 minute",
        NONE,
        "",
        Lock,
        None,
        K::Choice(Action::SystemPreference(SystemPreference::AutoLock(
            AutoLock::Minute
        )))
    ),
    row!(
        "lock.120",
        Some(P::AutoLock),
        "2 minutes",
        "2 minutes",
        NONE,
        "",
        Lock,
        None,
        K::Choice(Action::SystemPreference(SystemPreference::AutoLock(
            AutoLock::TwoMinutes
        )))
    ),
    row!(
        "lock.300",
        Some(P::AutoLock),
        "5 minutes",
        "5 minutes",
        NONE,
        "",
        Lock,
        None,
        K::Choice(Action::SystemPreference(SystemPreference::AutoLock(
            AutoLock::FiveMinutes
        )))
    ),
    row!(
        "privacy.apps",
        Some(P::Privacy),
        "Autorisations des applications",
        "App permissions",
        NONE,
        "camera microphone gps localisation permissions privacy autorisations",
        Shield,
        AppCount,
        K::Link(Action::Navigate(Screen::Privacy))
    ),
    row!(
        "privacy.system",
        Some(P::Privacy),
        "Protections système",
        "System protections",
        NONE,
        "coupures capteurs sensors kill switch",
        Shield,
        None,
        K::Link(Action::PrivacySystem)
    ),
    row!(
        "privacy.widgets",
        Some(P::Privacy),
        "Partage vers les widgets",
        "Widget sharing",
        NONE,
        "",
        Share,
        Fields,
        K::Link(Action::Navigate(Screen::Setting(P::WidgetData)))
    ),
    row!(
        "privacy.activity",
        Some(P::Privacy),
        "Journal des accès",
        "Access activity",
        NONE,
        "journal audit activite activity droits historique",
        Activity,
        None,
        K::Link(Action::Navigate(Screen::Activity))
    ),
    row!(
        "apps.store",
        Some(P::Applications),
        "G-Store",
        "G-Store",
        NONE,
        "store installer telecharger applications",
        Cloud,
        None,
        K::Link(Action::Store(gen_app_contract::store::Intent::Refresh))
    ),
];
// One public index per searchable route plus existing application identities.
// KeyPortfolio adds one u16 (two retained bytes) without changing search work.
// Five Assistant entries add five u16 public indices (10 bytes). The settings
// owner keeps its existing 512-byte bound and applications remain capped at64.
// The terminal startup preference needs one further u16.
pub(crate) const RESULT_CAPACITY: usize = 167;
const _: () = {
    let mut count = 0;
    let mut i = 0;
    while i < ENTRIES.len() {
        if ENTRIES[i].searchable() {
            count += 1;
        }
        i += 1;
    }
    assert!(count + gen_app_contract::APP_CAPACITY <= RESULT_CAPACITY);
};

pub(crate) fn folded(c: char) -> char {
    match c {
        'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' => 'e',
        'à' | 'â' | 'ä' | 'À' | 'Â' => 'a',
        'î' | 'ï' | 'Î' => 'i',
        'ô' | 'ö' | 'Ô' => 'o',
        'ù' | 'û' | 'ü' | 'Ù' => 'u',
        'ç' | 'Ç' => 'c',
        '_' | '/' | '-' => ' ',
        _ => c.to_ascii_lowercase(),
    }
}
pub(crate) fn contains(source: &str, token: &str) -> bool {
    source.char_indices().any(|(at, _)| {
        let mut chars = source[at..].chars().map(folded);
        token.chars().map(folded).all(|c| chars.next() == Some(c))
    })
}
pub(crate) fn matches(query: &str, name: &str, other: &str, tags: &str) -> bool {
    query
        .split_whitespace()
        .all(|word| contains(name, word) || contains(other, word) || contains(tags, word))
}
