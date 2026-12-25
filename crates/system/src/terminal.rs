//! Private supervisor messages. The presentation never supplies an identity or a role.
use crate::credential::{Secret, SecretBuffer};

pub const TABS: usize = 4;
pub const LINE: usize = 512;
/// Three full 32-cell lines on the trusted, non-scrolling prompt.
pub const REVIEW_BYTES: usize = 96;
pub const SCROLLBACK: usize = 64 * 1024;
pub const HISTORY: usize = 64;
pub const CHUNK: usize = 1024;
pub const PATH: usize = 160;
/// Commands and document names must not contain invisible direction changes
/// or line controls. File contents may contain line breaks.
pub fn visible_literal(value: &str) -> bool {
    value.chars().all(visible_character)
}
pub fn visible_character(ch: char) -> bool {
    !ch.is_control()
        && !matches!(ch,
            '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}')
}
/// Shared by the parser and the trusted UI. Every accepted byte fits the
/// prompt literally, without quoting, substitution or bidirectional layout.
pub fn reviewable(line: &str) -> bool {
    line.len() <= REVIEW_BYTES
        && line.split_ascii_whitespace().next() == Some("sudo")
        && line
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" .-_".contains(&c))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Ticket {
    pub tab: u8,
    pub session: u64,
    pub command: u64,
}
pub enum Input {
    Execute(SecretBuffer<LINE>),
    Complete(SecretBuffer<LINE>),
    Authorize(Secret),
    Cancel,
    Close,
}
#[derive(Clone, Copy, Default)]
pub struct Environment {
    pub gpu: bool,
    pub energy: bool,
    pub battery: Option<u8>,
    pub millivolts: Option<u16>,
    pub external_power: Option<bool>,
    pub utc: Option<u64>,
    pub power: crate::power::Capabilities,
    pub frame_us: Option<u64>,
    pub open_tabs: u8,
}
pub struct Request {
    pub ticket: Ticket,
    pub input: Input,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Navigation {
    Open([u8; 32]),
    Close([u8; 32]),
    Desktop,
    Fullscreen,
    Exit,
    Lock,
    Privacy,
    Power(crate::power::Action),
    Energy(bool),
    Connectivity(Radio),
    Rule {
        app: [u8; 32],
        resource: u8,
        allow: bool,
        seconds: u32,
    },
    RadioPolicy(Radio, bool),
}
impl Navigation {
    /// Exhaustive so new navigation effects must explicitly select a route.
    pub const fn administrative(self) -> bool {
        match self {
            Self::Power(_) | Self::Energy(_) | Self::Rule { .. } | Self::RadioPolicy(_, _) => true,
            Self::Open(_)
            | Self::Close(_)
            | Self::Desktop
            | Self::Fullscreen
            | Self::Exit
            | Self::Lock
            | Self::Privacy
            | Self::Connectivity(_) => false,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Response {
    Output,
    Error,
    Completion,
    Clear,
    Review,
    Done(i32),
    Navigate(Navigation),
}
/// Root requests are closed operations. No text is reinterpreted after authentication.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Administrative {
    Energy(bool),
    Restart,
    Shutdown,
    Permission {
        app: [u8; 32],
        resource: u8,
        allow: bool,
        seconds: u32,
    },
    Radio {
        control: Radio,
        enabled: bool,
    },
    RestartNetwork,
    Diagnosis(Diagnostic),
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Radio {
    Wifi,
    Bluetooth,
    Usb,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Diagnostic {
    Inventory,
    Drivers,
    Memory,
    Graphics,
    Storage,
    Interrupts,
    SelfTest,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileOp<'a> {
    List(&'a str),
    Tree(&'a str),
    Stat(&'a str),
    Directory(&'a str),
    Read(&'a str),
    Write(&'a str, &'a str, bool),
    Touch(&'a str),
    Mkdir(&'a str),
    Remove(&'a str),
    Copy(&'a str, &'a str),
    Move(&'a str, &'a str),
}
