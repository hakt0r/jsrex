//! The `jsrex_web` extension: the Web globals that stay in core.
//!
//! Everything cryptographic moved to the `rt:web` native module: hashing, HMAC,
//! the KDFs, AES, RSA, ECDSA/Ed25519/X25519, compression, image decoding and
//! HTML parsing are downloaded code now. What remains is what the runtime needs
//! before any app runs — `navigator` and `hardwareConcurrency` — plus
//! `localStorage`/`sessionStorage` and the Web Locks, which are tied to the
//! runtime's state directory and tick loop.
//!
//! `localStorage`/`sessionStorage` live here because jsrex has no origins and no
//! `location`, so there is exactly one store per process. `localStorage`
//! persists to `<state>/storage` (or `config.json` `storage`); `sessionStorage`
//! is memory-only and dies with the process. See `js/rt/web/storage.js` and
//! `ops/web/storage.rs`.

use std::io;

use deno_core::op2;

pub(crate) mod locks;
mod storage;

deno_core::extension!(
    jsrex_web,
    ops = [
        op_web_random,
        op_web_hardware_concurrency,
        op_web_navigator,
        locks::op_web_locks_acquire,
        locks::op_web_locks_release,
        locks::op_web_locks_query,
        storage::op_web_storage_load,
        storage::op_web_storage_save,
    ],
);

/// `op_web_random` — OS randomness. This stays in core because the runtime's own
/// bootstrap mints a client id before any app module loads; it is not a
/// capability an app can be denied.
#[op2]
#[buffer]
pub(crate) fn op_web_random(#[smi] len: u32) -> Result<Vec<u8>, io::Error> {
    let mut bytes = vec![0u8; len as usize];
    fill_random(&mut bytes)?;
    Ok(bytes)
}

fn fill_random(buf: &mut [u8]) -> io::Result<()> {
    let mut filled = 0;
    while filled < buf.len() {
        // SAFETY: `buf[filled..]` is a live slice; `getrandom(2)` writes at most
        // its length and returns the count or a negative errno.
        let n =
            unsafe { libc::getrandom(buf[filled..].as_mut_ptr().cast(), buf.len() - filled, 0) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        filled += n as usize;
    }
    Ok(())
}

#[op2(fast)]
pub(crate) fn op_web_hardware_concurrency() -> u32 {
    std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(1)
}

/// `op_web_navigator` — the `navigator` fields a plain script fragment cannot
/// read for itself: the locale (`$LANG` and friends) and the OS name. `onLine`
/// is not here: jsrex has no network-state source, so the JS surface reports a
/// constant `true` rather than guessing.
#[op2]
#[serde]
pub(crate) fn op_web_navigator() -> deno_core::serde_json::Value {
    let language = navigator_language();
    let mut map = deno_core::serde_json::Map::new();
    map.insert("language".to_string(), language.clone().into());
    map.insert("languages".to_string(), vec![language].into());
    map.insert("platform".to_string(), std::env::consts::OS.into());
    deno_core::serde_json::Value::Object(map)
}

/// `LC_ALL` wins over `LC_MESSAGES` over `LANG`; a posix locale is normalized
/// (`en_US.UTF-8` → `en-US`). No locale in the environment reads as `en-US`.
fn navigator_language() -> String {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(value) = std::env::var_os(key) {
            let text = value.to_string_lossy();
            let base = text.split(['.', '@']).next().unwrap_or("");
            if !base.is_empty() {
                return base.replace('_', "-");
            }
        }
    }
    "en-US".to_string()
}
