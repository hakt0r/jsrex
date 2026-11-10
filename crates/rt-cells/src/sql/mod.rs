mod types;

pub use types::{Migration, SqlRows, SqlStatement, SqlValue};

pub(crate) const SQL_DB_FILE: &str = "cell.sqlite";

#[cfg(feature = "sqlite")]
mod record;

#[cfg(feature = "sqlite")]
mod commit;
#[cfg(feature = "sqlite")]
mod history;
#[cfg(feature = "sqlite")]
mod replicate;
#[cfg(feature = "sqlite")]
mod schema;
#[cfg(feature = "sqlite")]
mod snapshot;
#[cfg(feature = "sqlite")]
mod store;
#[cfg(feature = "sqlite")]
mod value;

#[cfg(feature = "sqlite")]
pub(crate) use commit::{batch, lease, migrate, prune};
#[cfg(feature = "sqlite")]
pub(crate) use history::history;
#[cfg(feature = "sqlite")]
pub(crate) use replicate::{apply_segment, apply_snapshot, export, export_snapshot, write_lease};
#[cfg(feature = "sqlite")]
pub(crate) use store::Store;

#[cfg(not(feature = "sqlite"))]
pub(crate) fn unsupported() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "rt-cells: built without the sqlite feature",
    )
}
