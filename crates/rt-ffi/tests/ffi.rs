//! End-to-end tests: `dlopen` the platform C library and call real functions
//! through the marshalling path, then probe the error paths.
//!
//! These run against whatever `libc.so` this machine has (see
//! [`rt_ffi::probe_libc`]). Everything here is a stable, well-known function:
//! `getpid`, `strlen`, `abs`, `malloc`/`free`.

use std::ffi::c_void;

use rt_ffi::{Arg, Error, Ffi, FfiValue, Library, Signature};

/// The platform C library path, or skip the test if there isn't one.
macro_rules! libc_path {
    () => {
        match rt_ffi::probe_libc() {
            Some(path) => path,
            None => return,
        }
    };
}

fn sig(s: &str) -> Signature {
    s.parse().expect("test signature must parse")
}

#[test]
fn getpid_matches_this_process() {
    let libc = Library::open(libc_path!()).unwrap();
    // pid_t getpid(void);
    let getpid = libc.resolve("getpid", sig("i32()")).unwrap();
    let pid = getpid.call(&[]).unwrap().as_i32().unwrap();
    assert_eq!(pid as u32, std::process::id());
}

#[test]
fn strlen_over_c_strings() {
    let libc = Library::open(libc_path!()).unwrap();
    // size_t strlen(const char *);
    let strlen = libc.resolve("strlen", sig("i64(str)")).unwrap();

    assert_eq!(strlen.call(&[Arg::from("")]).unwrap().as_i64(), Some(0));
    assert_eq!(
        strlen.call(&[Arg::from("hello")]).unwrap().as_i64(),
        Some(5)
    );
    // Multi-byte UTF-8 counts bytes, not characters — the C string contract.
    assert_eq!(
        strlen.call(&[Arg::from("héllo")]).unwrap().as_i64(),
        Some(6)
    );
}

#[test]
fn signed_integer_arguments_and_returns() {
    let libc = Library::open(libc_path!()).unwrap();
    // int abs(int);
    let abs = libc.resolve("abs", sig("i32(i32)")).unwrap();
    assert_eq!(abs.call(&[Arg::I32(-5)]).unwrap().as_i32(), Some(5));
    assert_eq!(abs.call(&[Arg::I32(7)]).unwrap().as_i32(), Some(7));

    // i64 round-trips a value that does not fit in an i32.
    let labs = libc.resolve("labs", sig("i64(i64)")).unwrap();
    let big = -(i32::MAX as i64) - 1;
    assert_eq!(labs.call(&[Arg::I64(big)]).unwrap().as_i64(), Some(-big));
}

#[test]
fn pointer_return_and_argument_round_trip() {
    let libc = Library::open(libc_path!()).unwrap();
    // void *malloc(size_t);  void free(void *);
    let malloc = libc.resolve("malloc", sig("ptr(i64)")).unwrap();
    let free = libc.resolve("free", sig("void(ptr)")).unwrap();

    let ret = malloc.call(&[Arg::I64(64)]).unwrap();
    let ptr = ret.as_ptr().expect("malloc returns a pointer");
    assert!(!ptr.is_null(), "malloc(64) should not fail");

    // Hand the raw pointer back as an argument — the free() call must accept it.
    let freed = free.call(&[Arg::ptr(ptr)]).unwrap();
    assert_eq!(freed, rt_ffi::Ret::Void);
}

#[test]
fn bad_path_is_a_clear_error_not_a_panic() {
    let err = Library::open("/definitely/not/here/libnope.so.1").unwrap_err();
    match err {
        Error::Open { ref path, .. } => assert!(path.contains("libnope.so.1")),
        other => panic!("expected Error::Open, got {other:?}"),
    }
    // The message names the path, so a JS wrapper can surface it verbatim.
    assert!(err.to_string().contains("libnope.so.1"));
}

#[test]
fn bad_symbol_is_a_clear_error_not_a_panic() {
    let libc = Library::open(libc_path!()).unwrap();
    let err = libc
        .resolve("jsrex_definitely_not_a_symbol", sig("i32()"))
        .unwrap_err();
    match err {
        Error::Symbol { ref name, .. } => assert_eq!(name, "jsrex_definitely_not_a_symbol"),
        other => panic!("expected Error::Symbol, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// The ops-facing registry: opaque handles, no addresses crossing the boundary.
// ---------------------------------------------------------------------------

#[test]
fn registry_calls_through_opaque_handles() {
    let mut ffi = Ffi::new();
    let lib = ffi.dlopen(libc_path!()).unwrap();
    let strlen = ffi.symbol(lib, "strlen", sig("i64(str)")).unwrap();

    let value = ffi.invoke(strlen, &[Arg::from("abcd")]).unwrap();
    assert_eq!(value, FfiValue::I64(4));

    ffi.close(lib).unwrap();
}

#[test]
fn registry_interns_pointer_returns_as_handles() {
    let mut ffi = Ffi::new();
    let lib = ffi.dlopen(libc_path!()).unwrap();
    let malloc = ffi.symbol(lib, "malloc", sig("ptr(i64)")).unwrap();
    let free = ffi.symbol(lib, "free", sig("void(ptr)")).unwrap();

    // `malloc` returns a pointer; the registry hands back an opaque handle.
    let handle = match ffi.invoke(malloc, &[Arg::I64(32)]).unwrap() {
        FfiValue::Ptr(h) => h,
        other => panic!("expected a pointer handle, got {other:?}"),
    };
    assert_ne!(handle, 0, "a live malloc result must not be handle 0");

    // Turn the handle back into an argument for `free`.
    let arg = ffi.pointer_arg(handle).unwrap();
    assert!(matches!(arg, Arg::Ptr(p) if !p.is_null()));
    assert_eq!(ffi.invoke(free, &[arg]).unwrap(), FfiValue::Void);

    ffi.close(lib).unwrap();
}

#[test]
fn registry_errors_are_typed_and_do_not_panic() {
    let mut ffi = Ffi::new();

    assert!(matches!(
        ffi.dlopen("/no/such/object.so"),
        Err(Error::Open { .. })
    ));
    assert!(matches!(
        ffi.symbol(123, "x", sig("i32()")),
        Err(Error::UnknownLibrary(123))
    ));
    assert!(matches!(
        ffi.invoke(456, &[]),
        Err(Error::UnknownSymbol(456))
    ));
    assert!(matches!(ffi.close(789), Err(Error::UnknownLibrary(789))));
    assert!(matches!(
        ffi.resolve_handle(9999),
        Err(Error::UnknownHandle(9999))
    ));

    // A valid library with an unknown symbol also reports cleanly.
    if let Some(path) = rt_ffi::probe_libc() {
        let lib = ffi.dlopen(path).unwrap();
        assert!(matches!(
            ffi.symbol(lib, "jsrex_missing", sig("i32()")),
            Err(Error::Symbol { .. })
        ));
        ffi.close(lib).unwrap();
    }
}

#[test]
fn closing_retires_the_library_and_its_symbols() {
    let mut ffi = Ffi::new();
    let lib = ffi.dlopen(libc_path!()).unwrap();
    let sym = ffi.symbol(lib, "getpid", sig("i32()")).unwrap();
    assert_eq!(ffi.library_count(), 1);
    assert_eq!(ffi.symbol_count(), 1);

    ffi.close(lib).unwrap();
    assert_eq!(ffi.library_count(), 0);
    assert_eq!(
        ffi.symbol_count(),
        0,
        "closing a library retires its symbols"
    );

    // Both handles are now stale, and say so clearly.
    assert!(matches!(ffi.invoke(sym, &[]), Err(Error::UnknownSymbol(_))));
    assert!(matches!(ffi.close(lib), Err(Error::UnknownLibrary(_))));
}

#[cfg(unix)]
#[test]
fn this_resolves_the_programs_own_symbols() {
    // `Library::this()` is `dlopen(NULL)`; `strlen` comes from libc, which the
    // test binary links, so it must resolve.
    let this = Library::this().expect("dlopen(NULL) should succeed");
    let strlen = this.resolve("strlen", sig("i64(str)")).unwrap();
    assert_eq!(strlen.call(&[Arg::from("xyz")]).unwrap().as_i64(), Some(3));
}

#[test]
fn null_handle_is_not_a_live_pointer() {
    let ffi = Ffi::new();
    // Resolving NULL yields a null pointer, not an error, so callers can pass it
    // through to functions that accept a null `void *`.
    let arg: Arg = ffi.pointer_arg(0).unwrap();
    assert!(matches!(arg, Arg::Ptr(p) if p.is_null()));
    // `c_void` names the pointer class under test in the closure above.
    let _: Option<*mut c_void> = None;
}
