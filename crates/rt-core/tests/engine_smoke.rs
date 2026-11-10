//! End-to-end smoke for the `engine` build: construct a `JsRuntime`, resolve
//! `rt:` modules through the loader, and execute a module that exercises the
//! `rt:signals` surface plus `console`.
//!
//! This only compiles (and only runs) with `--features engine`, since it links
//! V8.
#![cfg(feature = "engine-core")]

#[path = "engine/mod.rs"]
mod engine;
