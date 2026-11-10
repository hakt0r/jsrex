use std::fmt;

/// A GPU operation that failed. Errors are values; no path in this crate
/// panics on a driver or validation failure.
#[derive(Debug)]
pub enum Error {
    /// No adapter matched the request. Mirrors WebGPU's `null` adapter.
    NoAdapter,
    /// `Adapter::request_device` failed.
    Device(String),
    /// A `wgpu` validation error captured by an error scope.
    Validation(String),
    /// An argument was outside the subset this crate supports.
    Invalid(String),
    /// A buffer range was not mappable, or the map did not complete in time.
    Buffer(String),
    /// A texture could not be created.
    Texture(String),
    /// A texture could not be exported as a dma-buf.
    Dmabuf(String),
    /// The GPU process was lost.
    Lost(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAdapter => f.write_str("no WebGPU adapter is available"),
            Self::Device(message) => write!(f, "requestDevice failed: {message}"),
            Self::Validation(message) => write!(f, "GPU validation failed: {message}"),
            Self::Invalid(message) => write!(f, "invalid GPU argument: {message}"),
            Self::Buffer(message) => write!(f, "buffer error: {message}"),
            Self::Texture(message) => write!(f, "texture error: {message}"),
            Self::Dmabuf(message) => write!(f, "dma-buf export failed: {message}"),
            Self::Lost(message) => write!(f, "GPU device lost: {message}"),
        }
    }
}

impl std::error::Error for Error {}
