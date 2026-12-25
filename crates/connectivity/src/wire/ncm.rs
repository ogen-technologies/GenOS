//! USB CDC-NCM NTB16/NDP16 framing, without CRC datagrams. Entire blocks are
//! validated before a datagram can be consumed; descriptor chains are bounded.
use crate::Failure;

pub const MAX_DATAGRAMS: usize = 32;
const MAX_NDPS: usize = 8;
const NTH16: [u8; 4] = *b"NCMH";
const NDP16: [u8; 4] = *b"NCM0";
#[derive(Clone, Copy, Default)]
struct Span {
    start: usize,
    end: usize,
}
impl Span {
    fn overlaps(self, other: Self) -> bool {
        self.start < other.end && other.start < self.end
    }
}

pub struct Ntb<'a> {
    bytes: &'a [u8],
    spans: [Span; MAX_DATAGRAMS],
    count: usize,
    pub sequence: u16,
}
impl<'a> Ntb<'a> {
    pub fn decode(bytes: &'a [u8], max_datagram: usize) -> Result<Self, Failure> {
        if bytes.len() < 12 || bytes[..4] != NTH16 || u16_at(bytes, 4)? != 12 || max_datagram < 14 {
            return Err(Failure::Invalid);
        }
        let length = usize::from(u16_at(bytes, 8)?);
        if length < 12 || length > bytes.len() {
            return Err(Failure::Invalid);
        }
        let bytes = &bytes[..length];
        let mut result = Self {
            bytes,
            spans: [Span::default(); MAX_DATAGRAMS],
            count: 0,
            sequence: u16_at(bytes, 6)?,
        };
        let mut ndps = [Span::default(); MAX_NDPS];
        let mut ndp_count = 0;
        let mut next = usize::from(u16_at(bytes, 10)?);
        while next != 0 {
            if ndp_count == MAX_NDPS
                || next < 12
                || !next.is_multiple_of(4)
                || next.checked_add(8).is_none_or(|end| end > length)
            {
                return Err(Failure::Invalid);
            }
            if bytes[next..next + 4] != NDP16 {
                return Err(Failure::Unsupported);
            }
            let size = usize::from(u16_at(bytes, next + 4)?);
            let end = next.checked_add(size).ok_or(Failure::Invalid)?;
            if size < 12 || !size.is_multiple_of(4) || end > length {
                return Err(Failure::Invalid);
            }
            let ndp = Span { start: next, end };
            if ndps[..ndp_count].iter().any(|span| span.overlaps(ndp)) {
                return Err(Failure::Invalid);
            }
            ndps[ndp_count] = ndp;
            ndp_count += 1;
            let mut terminated = false;
            for at in (next + 8..end).step_by(4) {
                let start = usize::from(u16_at(bytes, at)?);
                let size = usize::from(u16_at(bytes, at + 2)?);
                if start == 0 && size == 0 {
                    terminated = true;
                    continue;
                }
                if terminated || start < 12 || size < 14 || size > max_datagram {
                    return Err(Failure::Invalid);
                }
                let end = start
                    .checked_add(size)
                    .filter(|end| *end <= length)
                    .ok_or(Failure::Invalid)?;
                let span = Span { start, end };
                if result.spans[..result.count]
                    .iter()
                    .any(|other| span.overlaps(*other))
                {
                    return Err(Failure::Invalid);
                }
                if result.count == MAX_DATAGRAMS {
                    return Err(Failure::Capacity);
                }
                result.spans[result.count] = span;
                result.count += 1;
            }
            if !terminated {
                return Err(Failure::Invalid);
            }
            next = usize::from(u16_at(bytes, next + 6)?);
        }
        if result.spans[..result.count]
            .iter()
            .any(|span| ndps[..ndp_count].iter().any(|ndp| ndp.overlaps(*span)))
        {
            return Err(Failure::Invalid);
        }
        Ok(result)
    }
    pub fn datagrams(&self) -> impl ExactSizeIterator<Item = &'a [u8]> + '_ {
        self.spans[..self.count]
            .iter()
            .map(|s| &self.bytes[s.start..s.end])
    }
    pub fn datagram_ranges(&self) -> impl ExactSizeIterator<Item = core::ops::Range<usize>> + '_ {
        self.spans[..self.count].iter().map(|s| s.start..s.end)
    }
}

pub fn encode(
    sequence: u16,
    frames: &[&[u8]],
    output: &mut [u8],
    max_datagram: usize,
) -> Result<usize, Failure> {
    if frames.is_empty()
        || frames.len() > MAX_DATAGRAMS
        || frames
            .iter()
            .any(|f| f.len() < 14 || f.len() > max_datagram)
    {
        return Err(Failure::Invalid);
    }
    let ndp_length = 8 + (frames.len() + 1) * 4;
    let data_start = 12 + ndp_length;
    let mut total = data_start;
    for frame in frames {
        total = align4(total)?
            .checked_add(frame.len())
            .ok_or(Failure::Capacity)?;
    }
    if total > usize::from(u16::MAX) || total > output.len() {
        return Err(Failure::Capacity);
    }
    output[..total].fill(0);
    output[..4].copy_from_slice(&NTH16);
    put16(output, 4, 12);
    put16(output, 6, sequence);
    put16(output, 8, total as u16);
    put16(output, 10, 12);
    output[12..16].copy_from_slice(&NDP16);
    put16(output, 16, ndp_length as u16);
    let mut next = data_start;
    for (index, frame) in frames.iter().enumerate() {
        next = align4(next)?;
        put16(output, 20 + index * 4, next as u16);
        put16(output, 22 + index * 4, frame.len() as u16);
        output[next..next + frame.len()].copy_from_slice(frame);
        next += frame.len();
    }
    Ok(total)
}
fn u16_at(bytes: &[u8], at: usize) -> Result<u16, Failure> {
    let pair = bytes
        .get(at..at.checked_add(2).ok_or(Failure::Invalid)?)
        .ok_or(Failure::Invalid)?;
    Ok(u16::from_le_bytes([pair[0], pair[1]]))
}
fn put16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}
fn align4(value: usize) -> Result<usize, Failure> {
    value
        .checked_add(3)
        .map(|v| v & !3)
        .ok_or(Failure::Capacity)
}
