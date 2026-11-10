mod db;
mod parse;

pub use db::{Answer, Db, Zone, ZoneEntry};
pub use parse::{parse, ParseError};
