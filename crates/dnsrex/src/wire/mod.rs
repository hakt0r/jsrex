mod decode;
mod encode;

pub use decode::{decode, Edns, Query, QueryError};
pub use encode::Encoder;
