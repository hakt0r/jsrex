//! STUN (RFC 5389/8489) and TURN (RFC 5766/8656) for jsrex.
//!
//! Engine-free: the codec and state machines are plain Rust, and every
//! datagram rides `rt-net`'s UDP socket (which is `rt-ring`'s
//! `RecvMsg`/`SendTo`). There is no second socket stack, no C and no OpenSSL.
//!
//! The wire codec is in [`message`] and [`attr`]; [`client`] and [`server`]
//! drive binding transactions; [`turn`] adds UDP allocations, permissions,
//! channels and relaying. TURN v1 relays UDP only — TCP/TLS relay (RFC 6062)
//! is intentionally absent.
//!
//! ```
//! use rt_stun::message::{Class, Message, method};
//! let message = Message::new(method::BINDING, Class::Request, [7; 12]);
//! let bytes = message.encode().unwrap();
//! assert_eq!(Message::decode(&bytes).unwrap(), message);
//! ```

pub mod addr;
pub mod attr;
pub mod client;
pub mod error;
pub mod message;
pub mod server;
pub mod turn;

pub use client::{bind, Binding, BindingClient, ClientOptions, Progress};
pub use error::Error;
pub use message::{long_term_key, Class, Message};
pub use server::{Auth, BindingServer, Credential, ServerConfig, UdpBindingServer};
pub use turn::{TurnAllocation, TurnConfig, TurnServer, TurnServerConfig};

/// Frozen op names owned by this crate (contracts.md §2). ENGINE-FREE: `rt-core`
/// registers them with the engine at integration under `op_stun_*`/`op_turn_*`.
pub mod ops {
    pub const STUN_BIND: &str = "op_stun_bind";
    pub const STUN_SERVE: &str = "op_stun_serve";
    pub const STUN_SERVE_RUN: &str = "op_stun_serve_run";
    pub const STUN_SERVE_CLOSE: &str = "op_stun_serve_close";

    pub const TURN_ALLOCATE: &str = "op_turn_allocate";
    pub const TURN_REFRESH: &str = "op_turn_refresh";
    pub const TURN_PERMISSION: &str = "op_turn_create_permission";
    pub const TURN_CHANNEL_BIND: &str = "op_turn_channel_bind";
    pub const TURN_SEND: &str = "op_turn_send";
    pub const TURN_RECV: &str = "op_turn_recv";
    pub const TURN_CLOSE: &str = "op_turn_close";
    pub const TURN_SERVE: &str = "op_turn_serve";
    pub const TURN_SERVE_RUN: &str = "op_turn_serve_run";
    pub const TURN_SERVE_CLOSE: &str = "op_turn_serve_close";

    pub const ALL: &[&str] = &[
        STUN_BIND,
        STUN_SERVE,
        STUN_SERVE_RUN,
        STUN_SERVE_CLOSE,
        TURN_ALLOCATE,
        TURN_REFRESH,
        TURN_PERMISSION,
        TURN_CHANNEL_BIND,
        TURN_SEND,
        TURN_RECV,
        TURN_CLOSE,
        TURN_SERVE,
        TURN_SERVE_RUN,
        TURN_SERVE_CLOSE,
    ];
}
