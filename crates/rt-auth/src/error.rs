//! Errors from reaching and calling Linux-PAM.
//!
//! A rejected password is not an [`Error`]: it is an [`Outcome`] with
//! `ok == false`, because a denial is a value. An `Error` means the capability
//! itself could not be exercised — PAM is not installed, a symbol is missing, a
//! handle is dead — and is worth a JS exception.
//!
//! [`Outcome`]: crate::Outcome

use std::fmt;

/// Everything that can go wrong before PAM gets to answer.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// No `libpam` could be opened, so authentication is unavailable on this
    /// system. `detail` carries the last loader message.
    Unavailable {
        /// The last `dlopen` message, for the log line and the JS error.
        detail: String,
    },

    /// `libpam` opened but does not export a required entry point.
    Missing {
        /// The symbol that could not be resolved.
        name: &'static str,
    },

    /// A name passed to PAM contained an interior NUL byte.
    Nul {
        /// Which argument was rejected.
        field: &'static str,
    },

    /// PAM returned a success code but handed back a null handle.
    NullHandle,

    /// `pam_start` or another structural call failed. This is a broken PAM
    /// configuration (a missing `/etc/pam.d/<service>`, for example), not a
    /// rejected login; use [`Outcome`](crate::Outcome) for those.
    Pam {
        /// The PAM entry point that failed.
        call: &'static str,
        /// The PAM return code.
        code: i32,
    },

    /// A session handle that was never handed out, or one already closed.
    Session(u32),

    /// The live-session table is full.
    Exhausted,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unavailable { detail } => write!(
                f,
                "Linux-PAM is not available ({detail}); install libpam0g to use rt:auth"
            ),
            Error::Missing { name } => write!(f, "libpam does not export {name}"),
            Error::Nul { field } => write!(f, "{field} contains an interior NUL byte"),
            Error::NullHandle => write!(f, "PAM returned success without a handle"),
            Error::Pam { call, code } => {
                write!(f, "{call} failed: {} ({code})", crate::code_name(*code))
            }
            Error::Session(id) => write!(f, "unknown or closed auth session {id}"),
            Error::Exhausted => write!(f, "auth session table exhausted"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_name_the_capability_or_the_call() {
        let unavailable = Error::Unavailable {
            detail: "libpam.so.0: cannot open".to_string(),
        };
        assert!(unavailable.to_string().contains("libpam0g"));

        let pam = Error::Pam {
            call: "pam_start",
            code: 3,
        };
        assert_eq!(pam.to_string(), "pam_start failed: PAM_SERVICE_ERR (3)");
    }
}
