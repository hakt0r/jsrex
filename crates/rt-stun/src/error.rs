use std::fmt;
use std::io;

/// A STUN/TURN protocol or transport error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Fewer bytes than the fixed header or a declared attribute.
    Truncated,
    /// The first two bits of the message type are not zero.
    BadType,
    /// The magic cookie is absent (pre-RFC 5389 framing is not supported).
    BadCookie,
    /// The message length is not a multiple of four or overruns the datagram.
    BadLength,
    /// A comprehension-required attribute this codec does not understand.
    UnknownRequired(u16),
    /// An attribute value has the wrong shape.
    BadAttribute,
    /// An address attribute is malformed.
    BadAddress,
    /// MESSAGE-INTEGRITY (or its SHA-256 form) did not verify.
    Integrity,
    /// FINGERPRINT did not verify.
    Fingerprint,
    /// Long-term credentials were missing, stale or wrong.
    Unauthorized,
    /// No response arrived before the retransmission budget elapsed.
    Timeout,
    /// The peer answered with a STUN error code.
    Response(u16, String),
    /// A transport failure.
    Io(String),
    /// The requested operation is invalid in the current state.
    State(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Truncated => write!(f, "stun: truncated message"),
            Error::BadType => write!(f, "stun: not a STUN message"),
            Error::BadCookie => write!(f, "stun: missing magic cookie"),
            Error::BadLength => write!(f, "stun: bad message length"),
            Error::UnknownRequired(t) => write!(f, "stun: unknown required attribute {t:#06x}"),
            Error::BadAttribute => write!(f, "stun: malformed attribute"),
            Error::BadAddress => write!(f, "stun: malformed address attribute"),
            Error::Integrity => write!(f, "stun: message integrity failed"),
            Error::Fingerprint => write!(f, "stun: fingerprint failed"),
            Error::Unauthorized => write!(f, "stun: unauthorized"),
            Error::Timeout => write!(f, "stun: transaction timed out"),
            Error::Response(code, reason) => write!(f, "stun: error {code} {reason}"),
            Error::Io(e) => write!(f, "stun: io: {e}"),
            Error::State(e) => write!(f, "stun: state: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e.to_string())
    }
}
