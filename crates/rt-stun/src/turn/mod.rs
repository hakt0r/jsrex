//! TURN (RFC 5766/8656): UDP allocations, permissions, channels and relaying.
//!
//! v1 relays **UDP only**. TCP/TLS relay (RFC 6062) is deliberately absent.

mod auth;
pub mod client;
mod relay;
pub mod server;

pub use client::{allocate, TurnAllocation, TurnConfig};
pub use server::{TurnServer, TurnServerConfig};

/// Default allocation lifetime, in seconds.
pub const DEFAULT_LIFETIME: u32 = 600;
/// Permission lifetime, in seconds.
pub const PERMISSION_LIFETIME: u32 = 300;
/// Channel lifetime, in seconds.
pub const CHANNEL_LIFETIME: u32 = 600;
/// `REQUESTED-TRANSPORT` value for UDP.
pub const TRANSPORT_UDP: u8 = 17;
/// First channel number a client may bind.
pub const FIRST_CHANNEL: u16 = 0x4000;
/// Last channel number a client may bind.
pub const LAST_CHANNEL: u16 = 0x7fff;
