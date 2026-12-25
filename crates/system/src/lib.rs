//! Pure native system contracts. No UI, storage, network or board authority.
#![no_std]
#![forbid(unsafe_code)]
pub mod account;
pub mod assistant;
pub mod battery;
pub mod credential;
pub mod energy;
pub mod graphics;
pub mod locale;
pub mod messages;
pub mod power;
pub mod setup;
pub mod terminal;
pub mod time;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Unavailable,
    Denied,
    Busy,
    Capacity,
}
