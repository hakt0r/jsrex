//! systemd and logind integration as a runtime capability.
//!
//! Five small surfaces over the system bus plus one datagram:
//!
//! * [`notify`] sends `sd_notify`-style assignments to `$NOTIFY_SOCKET`, so a
//!   service unit with `Type=notify` can report readiness, status and watchdog
//!   liveness without linking `libsystemd`.
//! * [`status`] reads the manager's `SystemState` and its current job list in
//!   two one-shot method calls — cheap enough to poll from a boot splash.
//! * [`start_unit`], [`stop_unit`] and [`restart_unit`] submit a job and return
//!   its object path.
//! * [`units`] lists every unit `ListUnits` reports and [`unit_property`] reads
//!   one property of one unit.
//! * [`sessions`], [`can`] and [`power`] cover logind: who is logged in and
//!   whether this machine may power off, reboot, suspend or hibernate.
//!
//! # Why no D-Bus dependency
//!
//! `rt-os` already carries a minimal, in-tree D-Bus client for the desktop
//! portals; it speaks the wire protocol over a plain `UnixStream` and adds no
//! crates. The calls here are the same shape, so this crate reuses it instead of
//! pulling `zbus` (an async executor plus dozens of crates) or `rustbus` into the
//! dependency graph. `contracts.md` §5 records the choice.
//!
//! # Errors are values
//!
//! Every entry point returns [`io::Result`]. A missing `$NOTIFY_SOCKET`, an
//! unreachable system bus, a machine without logind or a reply that is not the
//! documented shape becomes an `Err` the JS wrapper turns into an exception;
//! nothing panics. [`unit_property`] is the one exception in spirit: a property
//! systemd does not have is `Ok(None)`, not an error.

#![forbid(unsafe_op_in_unsafe_fn)]
#![deny(missing_docs)]

use std::io;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};

mod bus;
mod logind;
mod manager;
pub mod plugin;
mod units;

pub use logind::{can, power, sessions, PowerAction, Session};
pub use manager::{restart_unit, start_unit, status, stop_unit, Job, Status};
pub use units::{unit_property, units, Unit};

/// Op namespace this crate owns (see `contracts.md` §2).
pub const OP_PREFIX: &str = "op_systemd_";

/// The frozen `op_systemd_*` names, and the wire format `rt-core` implements.
///
/// ```text
/// op_systemd_probe() -> bool
/// op_systemd_notify(payload: string) -> void
/// op_systemd_status() -> Status
/// op_systemd_unit_start(unit: string, mode: string) -> string
/// op_systemd_unit_stop(unit: string, mode: string) -> string
/// op_systemd_unit_restart(unit: string, mode: string) -> string
/// op_systemd_units() -> Units
/// op_systemd_unit_property(unit: string, property: string) -> value
/// op_systemd_sessions() -> Sessions
/// op_systemd_can(action: string) -> string
/// op_systemd_power(action: string, interactive: bool) -> void
/// ```
///
/// `payload` is the newline-separated `KEY=VALUE` text built by `rt:systemd`.
/// `Status` is `{ state, jobs }`; each job is
/// `{ id, unit, kind, state, job, unit_path }`. The unit ops return the job
/// object path. `Units` is `{ units: [Unit] }` with
/// `{ name, description, load, active, sub, following, object }` per unit;
/// `Sessions` is `{ sessions: [Session] }` with
/// `{ id, uid, user, seat, path }` per session. `action` is the D-Bus member
/// (`PowerOff`, `Reboot`, `Suspend`, `Hibernate`) and
/// `op_systemd_unit_property` yields a plain JSON value or null.
pub mod ops {
    /// Whether a system bus looks reachable.
    pub const OP_PROBE: &str = "op_systemd_probe";
    /// Send an `sd_notify` payload to `$NOTIFY_SOCKET`.
    pub const OP_NOTIFY: &str = "op_systemd_notify";
    /// Read the system state and the current job list.
    pub const OP_STATUS: &str = "op_systemd_status";
    /// Start a unit; returns its job object path.
    pub const OP_START: &str = "op_systemd_unit_start";
    /// Stop a unit; returns its job object path.
    pub const OP_STOP: &str = "op_systemd_unit_stop";
    /// Restart a unit; returns its job object path.
    pub const OP_RESTART: &str = "op_systemd_unit_restart";
    /// List every unit the manager knows.
    pub const OP_UNITS: &str = "op_systemd_units";
    /// Read one property of one unit.
    pub const OP_UNIT_PROPERTY: &str = "op_systemd_unit_property";
    /// List logind sessions.
    pub const OP_SESSIONS: &str = "op_systemd_sessions";
    /// Ask logind whether a power action is allowed.
    pub const OP_CAN: &str = "op_systemd_can";
    /// Ask logind to perform a power action.
    pub const OP_POWER: &str = "op_systemd_power";

    /// Every op this crate owns, in freeze order.
    pub const ALL: &[&str] = &[
        OP_PROBE,
        OP_NOTIFY,
        OP_STATUS,
        OP_START,
        OP_STOP,
        OP_RESTART,
        OP_UNITS,
        OP_UNIT_PROPERTY,
        OP_SESSIONS,
        OP_CAN,
        OP_POWER,
    ];
}

const NOTIFY_SOCKET: &str = "NOTIFY_SOCKET";
const SYSTEM_BUS_ENV: &str = "DBUS_SYSTEM_BUS_ADDRESS";
const SYSTEM_BUS_PATH: &str = "/run/dbus/system_bus_socket";

/// Whether a system bus is likely reachable: `$DBUS_SYSTEM_BUS_ADDRESS` is set
/// or the well-known socket exists.
pub fn probe() -> bool {
    std::env::var_os(SYSTEM_BUS_ENV).is_some() || std::path::Path::new(SYSTEM_BUS_PATH).exists()
}

/// Send an `sd_notify` payload (newline-separated `KEY=VALUE`) to
/// `$NOTIFY_SOCKET`.
///
/// A service started without systemd's notify socket has nowhere to send to, so
/// that is `ErrorKind::NotFound` rather than a silent success.
pub fn notify(payload: &str) -> io::Result<()> {
    let socket = std::env::var(NOTIFY_SOCKET).map_err(|_| missing_notify_socket())?;
    send(&socket, payload)
}

fn send(socket: &str, payload: &str) -> io::Result<()> {
    let address = socket_address(socket)?;
    UnixDatagram::unbound()?.send_to_addr(payload.as_bytes(), &address)?;
    Ok(())
}

fn socket_address(socket: &str) -> io::Result<SocketAddr> {
    match socket.strip_prefix('@') {
        Some(name) => SocketAddr::from_abstract_name(name),
        None => SocketAddr::from_pathname(socket),
    }
}

fn missing_notify_socket() -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        "NOTIFY_SOCKET is not set; run this under a systemd unit with Type=notify",
    )
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixDatagram;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    fn temp_socket() -> PathBuf {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "jsrex-systemd-{}-{serial}.sock",
            std::process::id()
        ))
    }

    #[test]
    fn op_names_are_prefixed_unique_and_exact() {
        for op in ops::ALL {
            assert!(op.starts_with(OP_PREFIX), "bad prefix: {op}");
        }
        let mut seen = ops::ALL.to_vec();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), ops::ALL.len(), "duplicate op name");
        assert_eq!(ops::OP_PROBE, "op_systemd_probe");
        assert_eq!(ops::OP_NOTIFY, "op_systemd_notify");
        assert_eq!(ops::OP_STATUS, "op_systemd_status");
        assert_eq!(ops::OP_START, "op_systemd_unit_start");
        assert_eq!(ops::OP_STOP, "op_systemd_unit_stop");
        assert_eq!(ops::OP_RESTART, "op_systemd_unit_restart");
        assert_eq!(ops::OP_UNITS, "op_systemd_units");
        assert_eq!(ops::OP_UNIT_PROPERTY, "op_systemd_unit_property");
        assert_eq!(ops::OP_SESSIONS, "op_systemd_sessions");
        assert_eq!(ops::OP_CAN, "op_systemd_can");
        assert_eq!(ops::OP_POWER, "op_systemd_power");
    }

    #[test]
    fn send_reaches_a_bound_datagram_socket() {
        let path = temp_socket();
        let receiver = UnixDatagram::bind(&path).expect("bind");
        let target = path.to_str().expect("utf-8 temp path");

        send(target, "READY=1\nSTATUS=ready").expect("send");

        let mut buffer = [0u8; 64];
        let read = receiver.recv(&mut buffer).expect("recv");
        assert_eq!(&buffer[..read], b"READY=1\nSTATUS=ready");
        std::fs::remove_file(&path).expect("clean up");
    }

    #[test]
    fn an_abstract_socket_name_builds_an_address() {
        assert!(socket_address("@jsrex-test").is_ok());
    }

    #[test]
    fn probe_is_a_plain_boolean() {
        let _ = probe();
    }
}
