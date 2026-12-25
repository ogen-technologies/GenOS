//! User-owned rendering preference, independent of an ISA, board or renderer.
#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Mode {
    #[default]
    Maximum = 0,
    Balanced = 1,
    Low = 2,
}
impl Mode {
    pub fn encode_record(self) -> [u8; 16] {
        let mut bytes = [0; 16];
        bytes[..5].copy_from_slice(b"OGFX\x01");
        bytes[5] = self as u8;
        bytes
    }
    pub fn decode_record(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 16 || &bytes[..5] != b"OGFX\x01" || bytes[6..].iter().any(|&v| v != 0) {
            return None;
        }
        Self::decode(bytes[5])
    }
    pub const ALL: [Self; 3] = [Self::Maximum, Self::Balanced, Self::Low];
    pub const fn decode(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Maximum),
            1 => Some(Self::Balanced),
            2 => Some(Self::Low),
            _ => None,
        }
    }
    pub const fn minimal_motion(self) -> bool {
        matches!(self, Self::Low)
    }
    pub const fn optics(self) -> bool {
        matches!(self, Self::Maximum)
    }
    pub const fn gradients(self) -> bool {
        !matches!(self, Self::Low)
    }
    pub const fn decorative_motion(self) -> bool {
        matches!(self, Self::Maximum)
    }
    pub const fn blur_radius(self, full: u8) -> u8 {
        match self {
            Self::Maximum => full,
            Self::Balanced => full,
            Self::Low => 0,
        }
    }
    pub const fn gpu_hz(self) -> u32 {
        match self {
            Self::Maximum => 120,
            Self::Balanced => 90,
            Self::Low => 60,
        }
    }
}
