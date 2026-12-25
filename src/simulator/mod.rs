//! Standalone text timing simulator. Launch it explicitly, then connect a
//! client. HELLO precedes PING/PONG, live PASSINGs and GETALL replays ending
//! in END. All passing times are milliseconds since the race started.

pub mod client;
pub mod decoder;
pub mod protocol;
pub mod scenario;

pub use client::{DecoderClient, DecoderConfig, DecoderEvent, DecoderHandle};
pub use decoder::{SimDecoder, SimDecoderHandle};
pub use protocol::{Message, Passing};
pub use scenario::{RiderSpec, Scenario};

#[cfg(test)]
mod tests;
