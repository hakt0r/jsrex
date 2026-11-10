use std::fmt;
use std::io;

/// Everything a secret-store operation can fail with. Errors are values: the
/// crate never panics on malformed input, a missing provider, or a failed tool.
#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Json(serde_json::Error),
    Crypto(String),
    Base64(String),
    Provider(String),
    Store(String),
    Process {
        program: String,
        code: Option<i32>,
        stderr: String,
    },
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Json(error) => write!(f, "invalid secrets JSON: {error}"),
            Self::Crypto(message) => write!(f, "{message}"),
            Self::Base64(message) => write!(f, "invalid secret payload: {message}"),
            Self::Provider(message) => write!(f, "{message}"),
            Self::Store(message) => write!(f, "{message}"),
            Self::Process {
                program,
                code,
                stderr,
            } => {
                let status =
                    code.map_or_else(|| "failed".to_string(), |code| format!("exited {code}"));
                if stderr.trim().is_empty() {
                    write!(f, "{program} {status}")
                } else {
                    write!(f, "{program} {status}: {}", stderr.trim())
                }
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Json(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}
