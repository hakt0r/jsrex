//! [`Library`] — a `dlopen`ed shared object — and [`Symbol`], a resolved,
//! signature-checked entry point into it.
//!
//! # The call mechanism, and why it is safe enough
//!
//! A C function has no runtime type. `dlsym` returns a `void *`; the only thing
//! that makes calling it well-defined is agreeing, out of band, on its signature.
//! This crate makes that agreement explicit: a symbol is resolved *with* a
//! [`Signature`], and every call is checked against it before any code runs.
//!
//! Under the supported subset (see [`crate::signature`]) every argument and every
//! return value is either a 32-bit integer, a 64-bit integer, or a pointer. On
//! the x86-64 System V and AArch64 AAPCS64 ABIs these all travel in general
//! purpose registers, one machine word wide. So a call can be lowered to a
//! fixed-arity function pointer taking `u64` slots and returning a `u64`:
//!
//! - an `i32` argument occupies the low 32 bits of its slot (the callee reads
//!   only those bits, so the upper bits are don't-care);
//! - an `i64` or `ptr` argument fills the slot;
//! - the return value is read from the single return register, then narrowed to
//!   `i32`, reinterpreted as `i64`, or reinterpreted as a pointer as the
//!   signature dictates.
//!
//! This is what lets one small dispatch table, indexed by arity, serve every
//! signature — no `libffi`, no per-signature trampolines.
//!
//! ## The limits of that guarantee
//!
//! The `unsafe` blocks in this module rest on exactly one obligation, stated
//! once and enforced as far as Rust can: **the signature registered for a symbol
//! must match the C function's real signature.** The marshaller checks arity,
//! argument types and integer widths, but it cannot see the foreign prototype. A
//! wrong signature — say, registering `i64(i32)` for a function that really takes
//! a `double` — is undefined behaviour, because the argument will land in an
//! integer register the callee never read. This is inherent to `dlopen` and is
//! part of the trusted-code contract (`contracts.md` §6); no sandbox is claimed
//! or implied.
//!
//! Two further restrictions follow from the same design and are checked where
//! possible:
//!
//! - **Floats are unsupported.** They use a separate register file, so the
//!   integer-slot trick would silently mis-pass them.
//! - **Variadic functions are unsupported.** They additionally require the
//!   caller to set the vector-register count; we cannot do that through a typed
//!   function pointer.

use std::ffi::{c_void, CString, OsStr};
use std::sync::Arc;

use crate::error::Error;
use crate::signature::{Arg, CType, Ret, Signature, MAX_ARGS};

/// An open shared object.
///
/// Wraps `dlopen`. The handle is reference-counted internally, so a [`Symbol`]
/// resolved from a library keeps the object loaded for as long as the symbol
/// lives, even if the [`Library`] itself is dropped. `Library::close` unloads it
/// once the last symbol is gone.
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use rt_ffi::{CType, Library, Signature};
/// # if let Some(path) = rt_ffi::probe_libc() {
/// let libc = Library::open(path)?;
/// let getpid = libc.resolve("getpid", Signature::new(CType::I32, [])?)?;
/// let _pid: i32 = getpid.call(&[])?.as_i32().unwrap();
/// # }
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct Library {
    inner: Arc<libloading::Library>,
}

impl Library {
    /// Open a shared object by path or soname, calling `dlopen` with `RTLD_LAZY`
    /// and no `RTLD_LOCAL` override.
    ///
    /// A missing or unloadable object is an [`Error::Open`], never a panic.
    ///
    /// # Safety
    ///
    /// The runtime trusts the loader: `dlopen` runs the object's initialisers as
    /// part of opening it. As with any `dlopen`, opening an untrusted object is
    /// executing untrusted code. This is a trusted-code runtime
    /// (`contracts.md` §6).
    pub fn open<P: AsRef<OsStr>>(path: P) -> Result<Self, Error> {
        let rendered = path.as_ref().to_string_lossy().into_owned();
        // SAFETY: our contract calls for dlopen semantics; the caller is trusted
        // and the returned Library owns the handle for its whole lifetime.
        let lib =
            unsafe { libloading::Library::new(path.as_ref()) }.map_err(|source| Error::Open {
                path: rendered,
                source,
            })?;
        Ok(Self {
            inner: Arc::new(lib),
        })
    }

    /// Open the running program itself, so its own exported symbols can be
    /// resolved. The `dlopen(NULL)` case.
    #[cfg(unix)]
    pub fn this() -> Result<Self, Error> {
        let raw = libloading::os::unix::Library::this();
        Ok(Self {
            inner: Arc::new(raw.into()),
        })
    }

    /// Resolve `name` and bind it to `signature`.
    ///
    /// This is the *registration* step: the signature is validated here and
    /// stored on the returned [`Symbol`], which checks arguments against it on
    /// every [`call`](Symbol::call). An unknown symbol is an [`Error::Symbol`].
    pub fn resolve(&self, name: &str, signature: Signature) -> Result<Symbol, Error> {
        let rendered = name.to_string();
        // SAFETY: `get` reinterprets the symbol address as the requested type.
        // We ask for the maximally generic `unsafe extern "C" fn()` — a bare code
        // pointer — and immediately keep only its address. We never call through
        // this particular type; the real type is chosen per-call from the
        // stored signature.
        let symbol: libloading::Symbol<'_, unsafe extern "C" fn()> =
            unsafe { self.inner.get(name.as_bytes()) }.map_err(|source| Error::Symbol {
                name: rendered,
                source,
            })?;
        let ptr = *symbol as *mut c_void;
        Ok(Symbol {
            // Keep the object loaded for as long as the symbol can be called.
            _lib: Arc::clone(&self.inner),
            ptr,
            signature,
        })
    }

    /// Bind a code address that was returned by a function in this library.
    ///
    /// Vulkan hands out device entry points as function pointers from
    /// `vkGetDeviceProcAddr`; they have no `dlsym` name. The library handle is
    /// kept alive, so the address stays callable for the `Symbol`'s lifetime.
    ///
    /// # Safety
    ///
    /// `ptr` must be a live function pointer belonging to this library, and
    /// `signature` must match the function's real prototype.
    pub fn symbol_at(&self, ptr: *mut c_void, signature: Signature) -> Symbol {
        Symbol {
            _lib: Arc::clone(&self.inner),
            ptr,
            signature,
        }
    }

    /// Unload the shared object.
    ///
    /// Because handles are reference-counted, this only unloads once every
    /// [`Symbol`] taken from this library has been dropped too; until then the
    /// object stays resident and the symbols remain callable. That ordering is
    /// what makes it sound to cache symbols independently of the `Library`
    /// value that produced them.
    pub fn close(self) -> Result<(), Error> {
        match Arc::try_unwrap(self.inner) {
            Ok(lib) => lib.close().map_err(|source| Error::Close { source }),
            // Other references (live symbols) remain; the object unloads when the
            // last one drops. This is not an error.
            Err(_) => Ok(()),
        }
    }
}

/// A resolved foreign function, bound to the [`Signature`] it was resolved with.
///
/// Cheap to [`clone`](Clone) (it shares the underlying library handle) but not
/// cheap to create — resolution does a `dlsym` — so resolve once and call many
/// times.
pub struct Symbol {
    // Field order matters only for documentation: the `Arc` guarantees the
    // library outlives the raw `ptr` for the whole lifetime of this struct.
    _lib: Arc<libloading::Library>,
    ptr: *mut c_void,
    signature: Signature,
}

// SAFETY: a `Symbol` is an `Arc<libloading::Library>` (itself `Send + Sync`) plus
// a code address, which is immutable and address-stable. Sharing it across
// threads shares the library handle correctly; the thread-safety of the foreign
// function being called is, as always in FFI, the caller's responsibility.
unsafe impl Send for Symbol {}
unsafe impl Sync for Symbol {}

impl Symbol {
    /// The signature this symbol was resolved with.
    pub fn signature(&self) -> &Signature {
        &self.signature
    }

    /// The raw code address of the symbol.
    ///
    /// Exposed for diagnostics and for handing to other FFI layers; the runtime
    /// itself always calls through [`call`](Symbol::call) so the signature stays
    /// checked.
    pub fn address(&self) -> *mut c_void {
        self.ptr
    }

    /// Call the function with `args`.
    ///
    /// Every argument is checked against the registered signature first:
    /// argument count, per-argument type, and (for `str`) that the text has no
    /// interior NUL. A mismatch is an [`Error`]; a well-typed call cannot be
    /// rejected here.
    ///
    /// # Safety contract
    ///
    /// This method is safe to *call*, but is only well-defined if the registered
    /// signature matches the foreign function's real prototype — the obligation
    /// documented at the module level. Passing a `ptr` argument whose pointee is
    /// not valid for the callee is likewise the caller's responsibility.
    pub fn call(&self, args: &[Arg]) -> Result<Ret, Error> {
        let expected = self.signature.args();
        if args.len() != expected.len() {
            return Err(Error::Arity {
                signature: self.signature.to_string(),
                expected: expected.len(),
                got: args.len(),
            });
        }

        let mut slots = [0u64; MAX_ARGS];
        // Owns the `CString`s backing any `str` arguments so their pointers stay
        // valid until the call returns.
        let mut strings: Vec<CString> = Vec::new();

        for (index, (arg, &want)) in args.iter().zip(expected).enumerate() {
            let got = arg.ctype();
            if got != want {
                return Err(Error::ArgType {
                    index,
                    expected: want,
                    got,
                });
            }
            slots[index] = match arg {
                // The low 32 bits are what the callee reads; the cast is exact
                // for `i32` and distinguishes values by their full width for
                // `i64`/`ptr`.
                Arg::I32(v) => *v as u64,
                Arg::I64(v) => *v as u64,
                Arg::Ptr(p) => *p as u64,
                Arg::Str(s) => {
                    let c = CString::new(s.as_str()).map_err(|_| Error::InteriorNul { index })?;
                    let p = c.as_ptr() as u64;
                    strings.push(c);
                    p
                }
            };
        }

        // SAFETY: `self.ptr` is a live code address (the library is kept loaded
        // by `self._lib`), and `slots[..n]` describes the arguments exactly as the
        // registered signature declares them. The `unsafe` obligation is the one
        // documented at module level: the registered signature must match the
        // real prototype. Reading the result as `u64` is valid for every
        // supported return class.
        let raw = unsafe { dispatch(self.ptr, &slots[..args.len()]) };

        Ok(match self.signature.ret() {
            CType::I32 => Ret::I32(raw as i32),
            CType::I64 => Ret::I64(raw as i64),
            CType::Ptr => Ret::Ptr(raw as *mut c_void),
            CType::Void => Ret::Void,
            // Rejected at registration; unreachable by construction.
            CType::Str => unreachable!("str return rejected by Signature::new"),
        })
    }
}

impl Clone for Symbol {
    fn clone(&self) -> Self {
        Self {
            _lib: Arc::clone(&self._lib),
            ptr: self.ptr,
            signature: self.signature.clone(),
        }
    }
}

impl std::fmt::Debug for Symbol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Symbol")
            .field("address", &self.ptr)
            .field("signature", &self.signature)
            .finish()
    }
}

/// Call the code at `ptr` with `args` interpreted as `u64` general-purpose
/// register slots, returning the value in the return register.
///
/// # Safety
///
/// `ptr` must be a valid code address, and `args.len()` must be the number of
/// integer/pointer arguments the function actually takes, with each element a
/// valid value for the corresponding parameter (see the module docs). Calling
/// with a mismatched arity or type is undefined behaviour.
unsafe fn dispatch(ptr: *mut c_void, args: &[u64]) -> u64 {
    // Each arm fixes a concrete `extern "C"` function-pointer type of the given
    // arity, all taking machine-word slots. Transmuting the code address to that
    // type and calling it is the whole mechanism; the arms are spelled out
    // because a function pointer's arity is part of its type and cannot be
    // abstracted over with a stable macro.
    macro_rules! call {
        ($($ty:ty),* => $($i:expr),*) => {{
            // SAFETY: transmuting a code address to a function pointer of this
            // arity. The caller upholds the signature obligation documented on
            // `dispatch`.
            let f: unsafe extern "C" fn($($ty),*) -> u64 =
                unsafe { std::mem::transmute(ptr) };
            // SAFETY: per the contract, `args` has one well-typed entry per
            // parameter.
            unsafe { f($(args[$i]),*) }
        }};
    }

    match args.len() {
        0 => call!( => ),
        1 => call!(u64 => 0),
        2 => call!(u64, u64 => 0, 1),
        3 => call!(u64, u64, u64 => 0, 1, 2),
        4 => call!(u64, u64, u64, u64 => 0, 1, 2, 3),
        5 => call!(u64, u64, u64, u64, u64 => 0, 1, 2, 3, 4),
        6 => call!(u64, u64, u64, u64, u64, u64 => 0, 1, 2, 3, 4, 5),
        7 => call!(u64, u64, u64, u64, u64, u64, u64 => 0, 1, 2, 3, 4, 5, 6),
        8 => call!(u64, u64, u64, u64, u64, u64, u64, u64 => 0, 1, 2, 3, 4, 5, 6, 7),
        9 => call!(u64, u64, u64, u64, u64, u64, u64, u64, u64 => 0, 1, 2, 3, 4, 5, 6, 7, 8),
        10 => {
            call!(u64, u64, u64, u64, u64, u64, u64, u64, u64, u64 => 0, 1, 2, 3, 4, 5, 6, 7, 8, 9)
        }
        11 => {
            call!(u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u64 => 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10)
        }
        // `Signature` caps arity at `MAX_ARGS`.
        _ => unreachable!("arity checked against MAX_ARGS before dispatch"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_bad_path_is_an_error_not_a_panic() {
        let err = Library::open("/nonexistent/jsrex/libnope.so.1").unwrap_err();
        assert!(matches!(err, Error::Open { .. }), "{err}");
        assert!(err.to_string().contains("libnope.so.1"));
    }

    #[test]
    fn resolve_bad_symbol_is_an_error_not_a_panic() {
        let Some(path) = crate::probe_libc() else {
            return;
        };
        let lib = Library::open(path).unwrap();
        let err = lib
            .resolve(
                "jsrex_no_such_symbol_xyz",
                Signature::new(CType::I32, []).unwrap(),
            )
            .unwrap_err();
        assert!(matches!(err, Error::Symbol { .. }), "{err}");
        assert!(err.to_string().contains("jsrex_no_such_symbol_xyz"));
    }

    #[test]
    fn arity_and_type_are_checked_before_the_call() {
        let Some(path) = crate::probe_libc() else {
            return;
        };
        let lib = Library::open(path).unwrap();
        // strlen: i64(str)
        let strlen = lib
            .resolve("strlen", Signature::new(CType::I64, [CType::Str]).unwrap())
            .unwrap();

        // Wrong arity.
        assert!(matches!(strlen.call(&[]), Err(Error::Arity { .. })));
        assert!(matches!(
            strlen.call(&[Arg::I64(0), Arg::I64(0)]),
            Err(Error::Arity { .. })
        ));
        // Right arity, wrong type.
        assert!(matches!(
            strlen.call(&[Arg::I64(0)]),
            Err(Error::ArgType { .. })
        ));
    }

    #[test]
    fn interior_nul_string_is_rejected() {
        let Some(path) = crate::probe_libc() else {
            return;
        };
        let lib = Library::open(path).unwrap();
        let strlen = lib
            .resolve("strlen", Signature::new(CType::I64, [CType::Str]).unwrap())
            .unwrap();
        let err = strlen.call(&[Arg::Str("a\0b".to_string())]).unwrap_err();
        assert!(matches!(err, Error::InteriorNul { index: 0 }), "{err}");
    }
}
