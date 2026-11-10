//! Track I — FFI via `dlopen`.
//!
//! Loads a shared object, resolves a symbol, and calls it through a small,
//! checked subset of C signatures. The engine-facing `op_ffi_*` ops are named
//! here (see [`ops`]) and registered by `rt-core`; this crate itself is pure Rust
//! with no `deno_core` dependency, so it builds and tests on its own.
//!
//! # Two layers
//!
//! - **Core API** — [`Library`] (open/resolve/close a shared object) and
//!   [`Symbol`] (a resolved, signature-checked function). This is what a Rust
//!   caller uses directly, and it is where the marshalling lives.
//! - **Ops registry** — [`Ffi`], an opaque-handle table the `op_ffi_*` ops sit
//!   on top of. It maps JS-visible integer handles back to live [`Library`]s and
//!   [`Symbol`]s, and interns pointer results so JS never sees an address.
//!
//! # A signature is registered before a symbol is called
//!
//! ```
//! use rt_ffi::{Arg, CType, Library, Signature};
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # if let Some(path) = rt_ffi::probe_libc() {
//! let libc = Library::open(path)?;
//! // size_t strlen(const char *);
//! let strlen = libc.resolve("strlen", Signature::new(CType::I64, [CType::Str])?)?;
//! assert_eq!(strlen.call(&[Arg::from("hello")])?.as_i64(), Some(5));
//! # }
//! # Ok(())
//! # }
//! ```
//!
//! # Supported signatures
//!
//! `i32`, `i64`, `str` (argument only) and `ptr`, with `void` as a return. See
//! [`signature`] for the table and [`library`] for the ABI contract those types
//! buy. In short: integer and pointer arguments and returns only — no floats, no
//! structs by value, no variadics.
//!
//! # The safety contract, stated once
//!
//! This is a runtime for trusted code; there is no sandbox by design
//! (`contracts.md` §6). The one obligation behind every `unsafe` block in this
//! crate is: **the [`Signature`] registered for a symbol must match the foreign
//! function's real C prototype.** The marshaller checks everything it can see
//! (arity, per-argument type, integer width, interior NULs), but it cannot see
//! the foreign prototype. A wrong signature — or a `ptr` argument pointing at
//! memory the callee may not touch — is undefined behaviour, exactly as it would
//! be in hand-written C. [`Library::open`] additionally runs the object's
//! initialisers, so loading untrusted objects runs untrusted code.

#![forbid(unsafe_op_in_unsafe_fn)]
#![deny(missing_docs)]

pub mod callback;
mod error;
mod library;
mod plugin;
mod registry;
pub mod signature;

pub use error::Error;
pub use library::{Library, Symbol};
pub use registry::{Ffi, FfiValue, Handle, LibId, SymId};
pub use signature::{Arg, CType, Ret, Signature, MAX_ARGS};

/// Op namespace this crate owns (see `contracts.md` §2).
pub const OP_PREFIX: &str = "op_ffi_";

/// The frozen `op_ffi_*` names, and the wire format `rt-core` implements against
/// them.
///
/// `rt-core` registers one `#[op2]` function per name; the names are the
/// contract and are asserted exactly by this crate's tests.
///
/// # Wire format
///
/// The four ops map one-to-one onto [`Ffi`]:
///
/// ```text
/// op_ffi_dlopen(path: string) -> number            // LibraryId
/// op_ffi_symbol(lib: number, name: string, sig: string) -> number   // SymId
/// op_ffi_call(sym: number, args_json: string) -> string             // FfiValue, JSON
/// op_ffi_close(lib: number) -> void
/// ```
///
/// `sig` is the compact [`Signature`](crate::Signature) spelling, e.g.
/// `"i64(str)"`.
///
/// `args_json` is a JSON array with one object per argument:
///
/// ```text
/// [{"t":"i32","v":123},
///  {"t":"i64","v":"123"},     // decimal string: exact, unlike a JS number
///  {"t":"str","v":"hello"},
///  {"t":"ptr","v":7}]         // opaque handle; 0 means NULL
/// ```
///
/// The return is a single JSON object of the same shape: `{"t":"i32","v":..}`,
/// `{"t":"i64","v":".."}`, `{"t":"ptr","v":<handle>}`, or `{"t":"void"}`. A
/// pointer result is always a [`Handle`](crate::Handle), so JS receives an opaque
/// token and never an address (`contracts.md` §3).
///
/// `serde_json` is intentionally *not* a dependency of this crate: `rt-core`
/// already carries it via `deno_core`, and single-sourcing the JSON there keeps
/// this crate's dependency surface to `libloading` alone.
pub mod ops {
    /// Load a shared object; returns an opaque library handle.
    pub const OP_DLOPEN: &str = "op_ffi_dlopen";
    /// Resolve a symbol and bind it to a signature; returns an opaque symbol
    /// handle.
    pub const OP_SYMBOL: &str = "op_ffi_symbol";
    /// Call a resolved symbol. Arguments arrive as a JSON string; the result is
    /// a JSON string.
    pub const OP_CALL: &str = "op_ffi_call";
    /// Unload a library and retire its symbols.
    pub const OP_CLOSE: &str = "op_ffi_close";
    /// Copy bytes out of memory named by an opaque pointer handle.
    pub const OP_READ: &str = "op_ffi_read";
    /// Copy bytes into memory named by an opaque pointer handle.
    pub const OP_WRITE: &str = "op_ffi_write";

    /// Call an address returned by a library function (Vulkan device entry points).
    pub const OP_CALL_PTR: &str = "op_ffi_call_ptr";

    /// Claim a callback slot and return the opaque handle naming its address.
    pub const OP_CALLBACK: &str = "op_ffi_callback";
    /// Take every recorded callback invocation, newest last, as JSON.
    pub const OP_DRAIN_CALLBACKS: &str = "op_ffi_drain_callbacks";
    /// Release a callback slot.
    pub const OP_RELEASE_CALLBACK: &str = "op_ffi_release_callback";

    /// Every op this crate owns, in freeze order.
    pub const ALL: &[&str] = &[
        OP_DLOPEN,
        OP_SYMBOL,
        OP_CALL,
        OP_CLOSE,
        OP_READ,
        OP_WRITE,
        OP_CALL_PTR,
        OP_CALLBACK,
        OP_DRAIN_CALLBACKS,
        OP_RELEASE_CALLBACK,
    ];
}

/// The shared-object names that name the C library on this platform, best first.
///
/// `dlopen` is given a name, not a symbol, so a "call libc" smoke test has to
/// know what the C library is called. This keeps that knowledge in one place for
/// both the Rust tests and JS integration.
pub const LIBC_CANDIDATES: &[&str] = &["libc.so.6", "libc.so"];

/// Open the platform C library, trying [`LIBC_CANDIDATES`] in order.
///
/// Returns the first name that `dlopen`s, or `None` if none does. Useful for
/// tests and as a convenient handle for `getpid`/`strlen`-style probes.
pub fn probe_libc() -> Option<&'static str> {
    LIBC_CANDIDATES
        .iter()
        .copied()
        .find(|name| Library::open(name).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn op_names_are_namespaced_and_unique() {
        for op in ops::ALL {
            assert!(op.starts_with(OP_PREFIX), "bad prefix: {op}");
        }
        let mut seen = ops::ALL.to_vec();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), ops::ALL.len(), "duplicate op name");

        // The exact frozen names rt-core registers against.
        assert_eq!(ops::OP_DLOPEN, "op_ffi_dlopen");
        assert_eq!(ops::OP_SYMBOL, "op_ffi_symbol");
        assert_eq!(ops::OP_CALL, "op_ffi_call");
        assert_eq!(ops::OP_CLOSE, "op_ffi_close");
        assert_eq!(ops::OP_READ, "op_ffi_read");
        assert_eq!(ops::OP_WRITE, "op_ffi_write");
        assert_eq!(ops::OP_CALL_PTR, "op_ffi_call_ptr");
        assert_eq!(ops::OP_CALLBACK, "op_ffi_callback");
        assert_eq!(ops::OP_DRAIN_CALLBACKS, "op_ffi_drain_callbacks");
        assert_eq!(ops::OP_RELEASE_CALLBACK, "op_ffi_release_callback");
    }

    #[test]
    fn prefix_matches_contract() {
        assert_eq!(OP_PREFIX, "op_ffi_");
        assert!(OP_PREFIX.starts_with("op_"));
    }
}
