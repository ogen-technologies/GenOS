//! Streaming, numeric-only projection of the selected OGEN RAM console.
//! No other kernel message, input, pointer, pixel or string is returned.
pub const RECORD_BYTES: usize =
    b"OGEN_BOOT_V1 id=00050001 stage=00000000 a=0000000000000000 b=0000000000000000".len();
const PREFIX: &[u8] = b"OGEN_BOOT_V1 id=00050001 stage=";
pub const STAGES: [u32; 9] = [0x4f0, 0x31, 0x491, 0x492, 0x493, 0x4f2, 0x4d2, 0x498, 0x66];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub stage: u32,
    pub a: u64,
    pub b: u64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub matched: bool,
    pub invalid: bool,
    pub count: u16,
    pub present: u16,
    pub values: [Record; 9],
    pub last: Record,
}
impl Summary {
    pub fn get(&self, stage: u32) -> Record {
        STAGES
            .iter()
            .position(|s| *s == stage)
            .map(|i| self.values[i])
            .unwrap_or_default()
    }
}
pub struct Parser {
    expected: [u64; 2],
    word: [u8; RECORD_BYTES],
    used: usize,
    selected: bool,
    summary: Summary,
}
fn hex(raw: &[u8]) -> Option<u64> {
    let mut n = 0u64;
    for byte in raw {
        n = n.checked_mul(16)?.checked_add(u64::from(match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            _ => return None,
        }))?;
    }
    Some(n)
}
impl Parser {
    pub fn new(nonce: &[u8]) -> Option<Self> {
        if nonce.len() != 32 {
            return None;
        }
        let mut bytes = [0u8; 16];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = hex(&nonce[2 * i..2 * i + 2])? as u8;
        }
        Some(Self {
            expected: [
                u64::from_le_bytes(bytes[..8].try_into().ok()?),
                u64::from_le_bytes(bytes[8..].try_into().ok()?),
            ],
            word: [0; RECORD_BYTES],
            used: 0,
            selected: false,
            summary: Summary::default(),
        })
    }
    pub fn push(&mut self, raw: &[u8]) {
        for &byte in raw {
            if self.used < PREFIX.len() && byte != PREFIX[self.used] {
                self.used = usize::from(byte == PREFIX[0]);
                if self.used == 1 {
                    self.word[0] = byte;
                }
                continue;
            }
            self.word[self.used] = byte;
            self.used += 1;
            if self.used != RECORD_BYTES {
                continue;
            }
            self.used = 0;
            let tail = &self.word[PREFIX.len()..];
            let record = if &tail[8..11] == b" a=" && &tail[27..30] == b" b=" {
                hex(&tail[..8])
                    .zip(hex(&tail[11..27]))
                    .zip(hex(&tail[30..46]))
                    .map(|((stage, a), b)| Record {
                        stage: stage as u32,
                        a,
                        b,
                    })
            } else {
                None
            };
            if let Some(record) = record {
                self.record(record);
            }
        }
    }
    fn record(&mut self, record: Record) {
        if record.stage == 1 {
            self.selected = [record.a, record.b] == self.expected;
            if self.selected {
                if self.summary.matched {
                    self.summary.invalid = true;
                }
                self.summary.matched = true;
            }
        }
        if !self.selected {
            return;
        }
        self.summary.count = self.summary.count.saturating_add(1);
        if self.summary.count > 160 {
            self.summary.invalid = true;
        }
        // Keep the FIRST failure: the terminal safe-return record can follow it.
        if let Some(index) = STAGES.iter().position(|s| *s == record.stage)
            && (record.stage != 0x498 || self.summary.present & (1 << index) == 0)
        {
            self.summary.values[index] = record;
            self.summary.present |= 1 << index;
        }
        self.summary.last = record;
    }
    pub fn finish(mut self) -> Summary {
        self.word.fill(0);
        self.summary
    }
}
