use crate::Error;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum Language {
    #[default]
    French,
    English,
}
impl Language {
    pub fn app(self, label: &str) -> &str {
        crate::messages::AppMessage::translate(self, label)
    }
    pub fn decode(v: u8) -> Result<Self, Error> {
        match v {
            0 => Ok(Self::French),
            1 => Ok(Self::English),
            _ => Err(Error::Invalid),
        }
    }
    pub const fn choose<'a>(self, fr: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::French => fr,
            Self::English => en,
        }
    }
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum KeyboardLayout {
    #[default]
    Azerty,
    Qwerty,
}
impl KeyboardLayout {
    pub fn decode(v: u8) -> Result<Self, Error> {
        match v {
            0 => Ok(Self::Azerty),
            1 => Ok(Self::Qwerty),
            _ => Err(Error::Invalid),
        }
    }
    pub const fn rows(self) -> [&'static str; 3] {
        match self {
            Self::Azerty => ["azertyuiop", "qsdfghjklm", "wxcvbn"],
            Self::Qwerty => ["qwertyuiop", "asdfghjkl", "zxcvbnm"],
        }
    }
}
