//! The outbound half of `rt-net`: the `fetch` client, DNS, UDP sockets, and
//! the WebSocket client.

pub mod cancel;
pub mod dns;
pub mod fetch;
pub mod stream;
pub mod udp;
pub mod unix;
pub mod ws;
