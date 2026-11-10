//! Linux-PAM authentication as a runtime capability.
//!
//! This is the "builtin sudo" surface: one call authenticates a user, one call
//! opens the PAM session that registers with logind, and one closes it. There is
//! no helper process, no socket, no setuid binary and no IPC. `libpam` is opened
//! with `dlopen` at call time, so it is never a link-time dependency; a system
//! without PAM builds this crate and answers [`probe`] with `false`.
//!
//! # Why this is native
//!
//! PAM's conversation is synchronous: it calls back and reads the response
//! before returning. `rt:ffi`'s callback pool cannot serve that (a JS callback
//! is delivered after the native call returns), so the conversation lives here as
//! a real `extern "C"` function. That is the whole reason this is a crate rather
//! than a few lines of JS.
//!
//! # Values, not exceptions
//!
//! A rejected password is an [`Outcome`] with `ok == false` — an ordinary value
//! the greeter renders. An [`Error`] means the capability could not be exercised
//! at all (PAM missing, a dead handle), which is worth an exception.
//!
//! # The password
//!
//! [`Secret`] owns its bytes and wipes them on drop. The copy the caller passed
//! in is outside this crate's reach; the `op_auth_verify` wrapper does not keep
//! it beyond the call, but V8's own string storage is not ours to erase.
//! Documents that matter: only call this from a process that is allowed to
//! authenticate (a greeter running as root), and give the service its own
//! `/etc/pam.d/<service>` file.

#![forbid(unsafe_op_in_unsafe_fn)]
#![deny(missing_docs)]

mod error;
mod pam;

pub mod plugin;

use std::ffi::{c_char, CStr};
use std::fmt;

pub use error::Error;

/// Op namespace this crate owns (see `contracts.md` §2).
pub const OP_PREFIX: &str = "op_auth_";

/// The frozen `op_auth_*` names, and the wire format `rt-core` implements.
///
/// ```text
/// op_auth_probe() -> bool
/// op_auth_verify(service: string, user: string, password: string) -> Outcome
/// op_auth_session_open(service, user, tty, display) -> Opened
/// op_auth_session_close(id: number) -> Outcome
/// ```
///
/// `tty` and `display` are empty strings for "not set". `Outcome` is
/// `{ ok, code, name, message }`; `Opened` adds `id` and `env` (`[[key, value]]`
/// from `pam_getenvlist`, which carries `XDG_SESSION_ID` from `pam_systemd`).
pub mod ops {
    /// Whether `libpam` can be opened on this system.
    pub const OP_PROBE: &str = "op_auth_probe";
    /// Authenticate a user and run `pam_acct_mgmt`.
    pub const OP_VERIFY: &str = "op_auth_verify";
    /// Open a PAM session; returns a handle for [`OP_CLOSE`] and the PAM env.
    pub const OP_OPEN: &str = "op_auth_session_open";
    /// Close a session opened by [`OP_OPEN`].
    pub const OP_CLOSE: &str = "op_auth_session_close";

    /// Every op this crate owns, in freeze order.
    pub const ALL: &[&str] = &[OP_PROBE, OP_VERIFY, OP_OPEN, OP_CLOSE];
}

/// The result of an authentication or session call.
///
/// `ok` is `code == PAM_SUCCESS`. `code` is the raw PAM return code, `name` its
/// stable `PAM_*` spelling, and `message` whatever `pam_strerror` said (falling
/// back to `name` when no handle is available).
#[derive(Clone, Debug)]
pub struct Outcome {
    /// Whether the call succeeded.
    pub ok: bool,
    /// The raw PAM return code (`0` is `PAM_SUCCESS`).
    pub code: i32,
    /// The stable name for `code`.
    pub name: &'static str,
    /// A human-readable message from PAM.
    pub message: String,
}

impl Outcome {
    pub(crate) fn new(code: i32, message: String) -> Self {
        Self {
            ok: code == 0,
            code,
            name: code_name(code),
            message,
        }
    }
}

/// A PAM session that is open in this process.
///
/// `id` is the handle for [`close_session`]. `env` is the PAM environment at
/// open time; `pam_systemd` puts `XDG_SESSION_ID` there and a greeter should
/// merge it into the session child's environment.
#[derive(Clone, Debug)]
pub struct Opened {
    /// Whether the session was opened.
    pub ok: bool,
    /// The handle for [`close_session`], or `0` when the open was refused.
    pub id: u32,
    /// The raw PAM return code.
    pub code: i32,
    /// The stable name for `code`.
    pub name: &'static str,
    /// A human-readable message from PAM.
    pub message: String,
    /// The PAM environment, as key/value pairs.
    pub env: Vec<(String, String)>,
}

impl Opened {
    pub(crate) fn opened(id: u32, code: i32, message: String, env: Vec<(String, String)>) -> Self {
        Self {
            ok: true,
            id,
            code,
            name: code_name(code),
            message,
            env,
        }
    }

    pub(crate) fn refused(code: i32, message: String) -> Self {
        Self {
            ok: false,
            id: 0,
            code,
            name: code_name(code),
            message,
            env: Vec::new(),
        }
    }
}

/// A password that wipes its bytes when dropped.
///
/// The value is copied once, NUL-terminated, and used for the conversation. It
/// deliberately does not implement `Display`, and its `Debug` is redacted.
pub struct Secret {
    bytes: Vec<u8>,
}

impl Secret {
    /// Copy `value` into a wiped-on-drop buffer.
    pub fn new(value: impl AsRef<[u8]>) -> Self {
        let raw = value.as_ref();
        let mut bytes = Vec::with_capacity(raw.len() + 1);
        bytes.extend_from_slice(raw);
        bytes.push(0);
        Self { bytes }
    }

    /// Whether the password is empty (a legitimate case for some PAM stacks).
    pub fn is_empty(&self) -> bool {
        self.bytes.len() <= 1
    }

    pub(crate) fn as_ptr(&self) -> *const c_char {
        self.bytes.as_ptr().cast()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.bytes);
    }
}

/// What to open a session for.
#[derive(Clone, Debug)]
pub struct SessionSpec<'a> {
    /// The PAM service name, i.e. the file under `/etc/pam.d`.
    pub service: &'a str,
    /// The account the session belongs to.
    pub user: &'a str,
    /// The controlling terminal, if any (set as `PAM_TTY`).
    pub tty: Option<&'a str>,
    /// The X display, if any (set as `PAM_XDISPLAY`).
    pub display: Option<&'a str>,
}

/// Whether Linux-PAM can be opened on this system.
pub fn probe() -> bool {
    pam::probe()
}

/// Authenticate `user` against `service` and run the account checks.
///
/// Returns an [`Outcome`] for both success and denial. Call it from the greeter
/// (which holds the privilege to authenticate), then start the session process
/// and let *that* process call [`open_session`], so `pam_systemd` registers the
/// session against the session's own pid.
pub fn verify(service: &str, user: &str, password: &Secret) -> Result<Outcome, Error> {
    pam::verify(service, user, password)
}

/// Open a PAM session in the calling process.
///
/// This is where `pam_systemd` registers with logind; run it in the process
/// that will own the session, not in the greeter. The live-session table is
/// per-thread, so the matching [`close_session`] must run on the same thread.
/// Keep the returned [`Opened`] handle and pass it to [`close_session`] before
/// that process exits.
pub fn open_session(spec: &SessionSpec<'_>) -> Result<Opened, Error> {
    pam::open_session(spec)
}

/// Close a session opened by [`open_session`] in this process.
pub fn close_session(id: u32) -> Result<Outcome, Error> {
    pam::close_session(id)
}

/// The stable `PAM_*` spelling of a return code.
pub fn code_name(code: i32) -> &'static str {
    match code {
        0 => "PAM_SUCCESS",
        1 => "PAM_OPEN_ERR",
        2 => "PAM_SYMBOL_ERR",
        3 => "PAM_SERVICE_ERR",
        4 => "PAM_SYSTEM_ERR",
        5 => "PAM_BUF_ERR",
        6 => "PAM_PERM_DENIED",
        7 => "PAM_AUTH_ERR",
        8 => "PAM_CRED_INSUFFICIENT",
        9 => "PAM_AUTHINFO_UNAVAIL",
        10 => "PAM_USER_UNKNOWN",
        11 => "PAM_MAXTRIES",
        12 => "PAM_NEW_AUTHTOK_REQD",
        13 => "PAM_ACCT_EXPIRED",
        14 => "PAM_SESSION_ERR",
        15 => "PAM_CRED_UNAVAIL",
        16 => "PAM_CRED_EXPIRED",
        17 => "PAM_CRED_ERR",
        18 => "PAM_NO_MODULE_DATA",
        19 => "PAM_CONV_ERR",
        20 => "PAM_AUTHTOK_ERR",
        21 => "PAM_AUTHTOK_RECOVERY_ERR",
        22 => "PAM_AUTHTOK_LOCK_BUSY",
        23 => "PAM_AUTHTOK_DISABLE_AGING",
        24 => "PAM_TRY_AGAIN",
        25 => "PAM_IGNORE",
        26 => "PAM_ABORT",
        27 => "PAM_AUTHTOK_EXPIRED",
        28 => "PAM_MODULE_UNKNOWN",
        29 => "PAM_BAD_ITEM",
        30 => "PAM_CONV_AGAIN",
        31 => "PAM_INCOMPLETE",
        _ => "PAM_UNKNOWN",
    }
}

pub(crate) fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: `byte` is a valid mutable reference into the slice.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// The answers a conversation may hand back. `password` is `None` while opening
/// a session, where a prompt is an error rather than a request for a secret.
pub(crate) struct Answers<'a> {
    pub(crate) user: &'a CStr,
    pub(crate) password: Option<&'a Secret>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn op_names_are_namespaced_unique_and_frozen() {
        for op in ops::ALL {
            assert!(op.starts_with(OP_PREFIX), "bad prefix: {op}");
        }
        let mut seen = ops::ALL.to_vec();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), ops::ALL.len(), "duplicate op name");
        assert_eq!(ops::OP_PROBE, "op_auth_probe");
        assert_eq!(ops::OP_VERIFY, "op_auth_verify");
        assert_eq!(ops::OP_OPEN, "op_auth_session_open");
        assert_eq!(ops::OP_CLOSE, "op_auth_session_close");
    }

    #[test]
    fn codes_have_stable_names() {
        assert_eq!(code_name(0), "PAM_SUCCESS");
        assert_eq!(code_name(7), "PAM_AUTH_ERR");
        assert_eq!(code_name(10), "PAM_USER_UNKNOWN");
        assert_eq!(code_name(19), "PAM_CONV_ERR");
        assert_eq!(code_name(999), "PAM_UNKNOWN");
    }

    #[test]
    fn outcomes_report_success_from_the_raw_code() {
        let ok = Outcome::new(0, "ok".to_string());
        assert!(ok.ok);
        assert_eq!(ok.name, "PAM_SUCCESS");
        let denied = Outcome::new(7, "denied".to_string());
        assert!(!denied.ok);
        assert_eq!(denied.name, "PAM_AUTH_ERR");
    }

    #[test]
    fn a_refused_session_has_no_handle() {
        let refused = Opened::refused(4, "system".to_string());
        assert!(!refused.ok);
        assert_eq!(refused.id, 0);
        assert!(refused.env.is_empty());
    }

    #[test]
    fn a_secret_is_nul_terminated_and_redacted() {
        let secret = Secret::new("hunter2");
        assert!(!secret.is_empty());
        let text = unsafe { CStr::from_ptr(secret.as_ptr()) };
        assert_eq!(text.to_bytes(), b"hunter2");
        assert_eq!(format!("{secret:?}"), "Secret(<redacted>)");
        assert!(Secret::new("").is_empty());
    }

    #[test]
    fn wiping_zeroes_every_byte() {
        let mut bytes = b"correct horse battery staple".to_vec();
        wipe(&mut bytes);
        assert!(bytes.iter().all(|byte| *byte == 0));
    }

    #[test]
    fn probe_is_a_plain_boolean() {
        let _ = probe();
    }
}
