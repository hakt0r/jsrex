use std::fmt;
use std::path::PathBuf;

#[derive(Debug)]
pub enum Error {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    Hash {
        path: PathBuf,
        expected: String,
        actual: String,
    },
    Load(String),
    /// A platform dependency (X11, GTK, …) is absent here. The module is simply
    /// not available on this host; it is not a broken installation.
    Unavailable(String),
    MissingSymbol,
    Abi {
        module: u32,
        runtime: u32,
    },
    BuildId {
        module: String,
        runtime: String,
    },
    Module {
        specifier: String,
        reason: String,
    },
    Manifest(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { path, source } => {
                write!(formatter, "cannot read {}: {source}", path.display())
            }
            Error::Hash {
                path,
                expected,
                actual,
            } => write!(
                formatter,
                "module {} failed its hash check (expected {expected}, got {actual})",
                path.display()
            ),
            Error::Load(reason) => write!(formatter, "cannot load module: {reason}"),
            Error::Unavailable(reason) => {
                write!(formatter, "no platform dependency here: {reason}")
            }
            Error::MissingSymbol => write!(
                formatter,
                "module does not export `jsrex_plugin_v1` (not a jsrex module)"
            ),
            Error::Abi { module, runtime } => write!(
                formatter,
                "module ABI {module} does not match runtime ABI {runtime}"
            ),
            Error::BuildId { module, runtime } => write!(
                formatter,
                "module was built for {module}, this runtime is {runtime}"
            ),
            Error::Module { specifier, reason } => {
                write!(formatter, "module {specifier}: {reason}")
            }
            Error::Manifest(reason) => write!(formatter, "invalid module manifest: {reason}"),
        }
    }
}

impl std::error::Error for Error {}
