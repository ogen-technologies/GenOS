//! Allocation-free RTP/RTCP and bounded audio playout primitives.
//! Packet authentication and codec negotiation precede use of these parsers.
#![no_std]
#![forbid(unsafe_code)]

pub mod audio;
pub mod dtmf;
pub mod jitter;
pub mod rtcp;
pub mod rtp;
pub mod voice;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Truncated,
    Version,
    Syntax,
    Capacity,
    Duplicate,
    Late,
    TooEarly,
    WrongSource,
    ClockRollback,
    Exhausted,
}
