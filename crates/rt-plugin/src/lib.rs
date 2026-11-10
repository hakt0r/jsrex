//! The contract between the jsrex runtime and a downloadable `rt:` module.
//!
//! Base crates stay engine-free; a module crate wraps one capability (audio,
//! GPU, a protocol family) and exports a [`PluginV1`] table. `rt-core` maps each
//! declared op to a `deno_core` op name, so existing JS keeps calling
//! `core.op("op_*")` unchanged. A module that is not installed simply has no
//! registered op, and that call throws exactly like any unknown op.

pub mod abi;
pub mod manifest;

#[cfg(feature = "loader")]
pub mod loader;

pub use abi::{
    Arg, Args, Bytes, HostHandle, HostV1, OpDesc, OpFn, Out, PluginV1, Ret, ABI_VERSION, SYMBOL,
};
pub use abi::{
    KIND_BOOL, KIND_BYTES, KIND_ERROR, KIND_F64, KIND_JSON, KIND_STR, KIND_U32, KIND_UNIT,
};
pub use manifest::{Entry, Manifest, Package, ALL_SPECIFIER, MANIFEST_FILE};
