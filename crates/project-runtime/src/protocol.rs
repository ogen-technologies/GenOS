//! Pure wire codecs. Network admission and socket ownership live in
//! gen-project-connectors and are never pulled into preview or UI.
pub mod framing;
pub mod modbus;
pub use framing::{Frames, MESSAGE_BYTES};
pub use modbus::{modbus_read, modbus_response};
