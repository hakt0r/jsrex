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
