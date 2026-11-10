//! [`Ffi`] — the ops-facing registry.
//!
//! [`Library`] and [`Symbol`] are the safe, borrowed-ish core API a Rust caller
//! uses directly. An `op_ffi_*` op cannot hold a Rust reference across V8 calls,
//! though: it holds an *opaque integer handle* and looks the object up when the
//! next op arrives. `Ffi` is that handle table, and it is the whole reason the
//! ops layer of this crate exists.
//!
//! Two invariants make the table sound:
//!
//! - **Handles name, never address.** A [`LibId`], [`SymId`] or [`Handle`] is a
//!   monotonic counter, not a pointer value. This is how the crate honours the
//!   JS rule that "JS never sees a raw fd, pointer, or native handle"
//!   (`contracts.md` §3): a pointer returned by a call comes back to JS as an
//!   opaque `Handle`, and JS can only ever hand that handle back, not dereference
//!   it.
//! - **Ids are never reused.** Closing a library clears its slot; the id is
//!   retired. A stale id therefore resolves to a clear [`Error::UnknownLibrary`]
//!   instead of silently naming a different object.

use std::collections::HashMap;
use std::ffi::c_void;

use crate::callback::{self, CallbackId};
use crate::error::Error;
use crate::library::{Library, Symbol};
use crate::signature::{Arg, CType, Ret, Signature};

/// Opaque handle to a loaded library.
pub type LibId = u32;
/// Opaque handle to a resolved symbol.
pub type SymId = u32;
/// Opaque handle to a pointer returned by a call. `0` is reserved and never
/// handed out, so it can stand for `NULL`.
pub type Handle = u64;

/// A call result in JS-facing form.
///
/// Identical to [`Ret`] except that a pointer return is an opaque [`Handle`]
/// rather than an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FfiValue {
    /// An `i32` result.
    I32(i32),
    /// An `i64` result.
    I64(i64),
    /// An opaque handle wrapping a `ptr` result.
    Ptr(Handle),
    /// A `void` result.
    Void,
}

/// The registry of open libraries, resolved symbols, and opaque pointer handles.
///
/// Built for `rt-core` to own as op state: `dlopen`/`symbol`/`invoke`/`close`
/// correspond one-to-one to the `op_ffi_*` ops.
pub struct Ffi {
    libs: HashMap<LibId, Library>,
    // Each symbol records the library it came from, so `close` can retire them
    // together.
    syms: HashMap<SymId, (LibId, Symbol)>,
    // A pointer result can be handed back to the same or another symbol later
    // (the classic `open` → `read`/`write` → `close` shape). Handles keep those
    // pointers reachable without exposing the address.
    handles: HashMap<Handle, *mut c_void>,
    callbacks: HashMap<Handle, CallbackId>,
    next_lib: LibId,
    next_sym: SymId,
    next_handle: Handle,
}

impl Ffi {
    /// An empty registry.
    pub fn new() -> Self {
        Self {
            libs: HashMap::new(),
            syms: HashMap::new(),
            handles: HashMap::new(),
            callbacks: HashMap::new(),
            next_lib: 0,
            next_sym: 0,
            // Reserve handle 0 for NULL.
            next_handle: 1,
        }
    }

    /// Load a shared object and return its opaque handle.
    pub fn dlopen(&mut self, path: &str) -> Result<LibId, Error> {
        self.insert_library(Library::open(path)?)
    }

    /// Load the running program's own symbols (`dlopen(NULL)`).
    #[cfg(unix)]
    pub fn dlopen_self(&mut self) -> Result<LibId, Error> {
        self.insert_library(Library::this()?)
    }

    fn insert_library(&mut self, lib: Library) -> Result<LibId, Error> {
        let id = self.next_lib;
        self.next_lib = self
            .next_lib
            .checked_add(1)
            .ok_or(Error::Exhausted { what: "library" })?;
        self.libs.insert(id, lib);
        Ok(id)
    }

    /// Resolve `name` in library `lib`, bind it to `signature`, and return its
    /// opaque symbol handle.
    pub fn symbol(&mut self, lib: LibId, name: &str, signature: Signature) -> Result<SymId, Error> {
        let library = self.libs.get(&lib).ok_or(Error::UnknownLibrary(lib))?;
        let symbol = library.resolve(name, signature)?;

        let id = self.next_sym;
        self.next_sym = self
            .next_sym
            .checked_add(1)
            .ok_or(Error::Exhausted { what: "symbol" })?;
        self.syms.insert(id, (lib, symbol));
        Ok(id)
    }

    /// Call symbol `sym`.
    ///
    /// Pointer returns are interned into the handle table before being returned,
    /// so the [`FfiValue::Ptr`] carries an opaque [`Handle`]. Raw handles can be
    /// turned back into `Arg::Ptr` with [`pointer_arg`](Ffi::pointer_arg).
    pub fn invoke(&mut self, sym: SymId, args: &[Arg]) -> Result<FfiValue, Error> {
        // Resolve the symbol and run the call, releasing the immutable borrow of
        // `self` before we touch the handle table.
        let ret = {
            let (_, symbol) = self.syms.get(&sym).ok_or(Error::UnknownSymbol(sym))?;
            symbol.call(args)?
        };
        Ok(match ret {
            Ret::I32(v) => FfiValue::I32(v),
            Ret::I64(v) => FfiValue::I64(v),
            Ret::Void => FfiValue::Void,
            Ret::Ptr(p) => FfiValue::Ptr(self.intern_ptr(p)),
        })
    }

    /// Unload library `lib`, retiring its handle and every symbol resolved from
    /// it.
    ///
    /// Live [`Symbol`]s in the table are dropped here; because each holds its own
    /// reference to the shared object, the object is only actually unloaded once
    /// the last one is gone.
    pub fn close(&mut self, lib: LibId) -> Result<(), Error> {
        let library = self.libs.remove(&lib).ok_or(Error::UnknownLibrary(lib))?;
        // Retire every symbol resolved from this library. Dropping them releases
        // their references to the shared object; the object itself only unloads
        // once no symbol (in or out of this table) still holds one.
        self.syms.retain(|_, (owner, _)| *owner != lib);
        library.close()
    }

    /// Store a raw pointer and return its opaque handle.
    ///
    /// A null pointer interns as handle `0`, which is reserved and never assigned
    /// to a live pointer.
    pub fn intern_ptr(&mut self, ptr: *mut c_void) -> Handle {
        if ptr.is_null() {
            return 0;
        }
        let id = self.next_handle;
        self.next_handle = self.next_handle.wrapping_add(1).max(1);
        self.handles.insert(id, ptr);
        id
    }

    /// Resolve an opaque handle back to the pointer it wraps.
    pub fn resolve_handle(&self, handle: Handle) -> Result<*mut c_void, Error> {
        if handle == 0 {
            return Ok(std::ptr::null_mut());
        }
        self.handles
            .get(&handle)
            .copied()
            .ok_or(Error::UnknownHandle(handle))
    }

    /// Build a `ptr` argument from an opaque handle.
    pub fn pointer_arg(&self, handle: Handle) -> Result<Arg, Error> {
        Ok(Arg::Ptr(self.resolve_handle(handle)?))
    }

    /// Claim a callback slot and return a handle naming its address.
    ///
    /// Hand the handle to a symbol as a `ptr` argument; the trampoline records
    /// every call and [`drain_callbacks`](Self::drain_callbacks) turns the
    /// records into values.
    pub fn callback(&mut self, signature: Signature) -> Result<Handle, Error> {
        let id = callback::register(signature)?;
        let handle = self.intern_ptr(callback::address(id));
        self.callbacks.insert(handle, id);
        Ok(handle)
    }

    /// Release a callback slot and retire its handle.
    pub fn release_callback(&mut self, handle: Handle) -> Result<(), Error> {
        let id = self
            .callbacks
            .remove(&handle)
            .ok_or(Error::UnknownHandle(handle))?;
        self.handles.remove(&handle);
        callback::release(id);
        Ok(())
    }

    /// Whether `handle` names a live callback.
    pub fn is_callback(&self, handle: Handle) -> bool {
        self.callbacks.contains_key(&handle)
    }

    /// Take every recorded callback invocation, oldest first.
    ///
    /// Calls whose callback has been released are dropped.
    pub fn drain_callbacks(&mut self) -> Vec<(Handle, Vec<FfiValue>)> {
        let calls = callback::drain();
        let mut out = Vec::with_capacity(calls.len());
        for call in calls {
            let Some(handle) = self
                .callbacks
                .iter()
                .find(|(_, id)| **id == call.id)
                .map(|(handle, _)| *handle)
            else {
                continue;
            };
            let Some(signature) = callback::signature(call.id) else {
                continue;
            };
            let mut values = Vec::with_capacity(call.slots.len());
            for (index, slot) in call.slots.iter().enumerate() {
                match signature.args().get(index) {
                    Some(CType::I32) => values.push(FfiValue::I32(*slot as i32)),
                    Some(CType::I64) => values.push(FfiValue::I64(*slot as i64)),
                    Some(CType::Ptr) => {
                        values.push(FfiValue::Ptr(self.intern_ptr(*slot as *mut c_void)))
                    }
                    _ => break,
                }
            }
            out.push((handle, values));
        }
        out
    }

    /// Call a code address returned by this library, e.g. a Vulkan device
    /// entry point from `vkGetDeviceProcAddr`.
    ///
    /// The handle must wrap a live function pointer belonging to `lib`; the
    /// registered signature is checked exactly as for [`invoke`](Self::invoke).
    pub fn call_at(
        &mut self,
        lib: LibId,
        handle: Handle,
        signature: Signature,
        args: &[Arg],
    ) -> Result<FfiValue, Error> {
        let ptr = self.resolve_handle(handle)?;
        let ret = {
            let library = self.libs.get(&lib).ok_or(Error::UnknownLibrary(lib))?;
            library.symbol_at(ptr, signature).call(args)?
        };
        Ok(match ret {
            Ret::I32(v) => FfiValue::I32(v),
            Ret::I64(v) => FfiValue::I64(v),
            Ret::Void => FfiValue::Void,
            Ret::Ptr(p) => FfiValue::Ptr(self.intern_ptr(p)),
        })
    }

    /// Copy `len` bytes out of the memory named by `handle`.
    ///
    /// The handle must wrap a live pointer the caller is allowed to read. This
    /// is the only way JS sees memory behind an FFI pointer; the copy is
    /// explicit and named, and the address never crosses the boundary.
    pub fn read_memory(&self, handle: Handle, len: usize) -> Result<Vec<u8>, Error> {
        if handle == 0 {
            return Err(Error::NullPointer);
        }
        let ptr = self.resolve_handle(handle)?;
        if ptr.is_null() {
            return Err(Error::NullPointer);
        }
        let mut out = vec![0u8; len];
        // SAFETY: the handle resolves to a live pointer and the caller promises
        // `len` readable bytes from it (the FFI trusted-code contract). The
        // destination is a fresh Vec of exactly `len` bytes.
        unsafe { std::ptr::copy_nonoverlapping(ptr as *const u8, out.as_mut_ptr(), len) };
        Ok(out)
    }

    /// Copy `data` into the memory named by `handle`.
    pub fn write_memory(&self, handle: Handle, data: &[u8]) -> Result<(), Error> {
        if handle == 0 {
            return Err(Error::NullPointer);
        }
        let ptr = self.resolve_handle(handle)?;
        if ptr.is_null() {
            return Err(Error::NullPointer);
        }
        // SAFETY: the handle resolves to a live pointer and the caller promises
        // `data.len()` writable bytes at it (the FFI trusted-code contract).
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), ptr as *mut u8, data.len()) };
        Ok(())
    }

    /// How many libraries are currently open (for metrics and tests).
    pub fn library_count(&self) -> usize {
        self.libs.len()
    }

    /// How many symbols are currently resolved (for metrics and tests).
    pub fn symbol_count(&self) -> usize {
        self.syms.len()
    }
}

impl Default for Ffi {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Ffi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ffi")
            .field("libraries", &self.libs.len())
            .field("symbols", &self.syms.len())
            .field("handles", &self.handles.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signature::CType;

    #[test]
    fn unknown_ids_are_clear_errors() {
        let mut ffi = Ffi::new();
        assert!(matches!(
            ffi.dlopen("/no/such/lib.so"),
            Err(Error::Open { .. })
        ));
        assert!(matches!(
            ffi.symbol(99, "x", Signature::new(CType::I32, []).unwrap()),
            Err(Error::UnknownLibrary(99))
        ));
        assert!(matches!(ffi.invoke(7, &[]), Err(Error::UnknownSymbol(7))));
        assert!(matches!(ffi.close(3), Err(Error::UnknownLibrary(3))));
        assert!(matches!(
            ffi.resolve_handle(42),
            Err(Error::UnknownHandle(42))
        ));
    }

    #[test]
    fn null_pointer_round_trips_as_handle_zero() {
        let mut ffi = Ffi::new();
        assert_eq!(ffi.intern_ptr(std::ptr::null_mut()), 0);
        assert_eq!(ffi.resolve_handle(0).unwrap(), std::ptr::null_mut());
        assert!(ffi.pointer_arg(0).is_ok());
    }

    #[test]
    fn handle_round_trips_a_real_pointer() {
        let mut ffi = Ffi::new();
        let mut value = 0u8;
        let ptr: *mut c_void = &mut value as *mut u8 as *mut c_void;
        let handle = ffi.intern_ptr(ptr);
        assert_ne!(handle, 0);
        assert_eq!(ffi.resolve_handle(handle).unwrap(), ptr);
    }
}
