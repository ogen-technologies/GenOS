//! Checked wire formats. These parsers do not allocate, perform I/O or claim a
//! radio/USB function is implemented merely because a packet can be decoded.
pub mod bluetooth;
pub mod mtp;
pub mod ncm;
pub mod wifi;
