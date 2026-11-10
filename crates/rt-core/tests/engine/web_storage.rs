use super::support::run_bounded;

/// `localStorage`/`sessionStorage` semantics and the file-backed persistence of
/// `local`. The first runtime writes; a second, fresh runtime must read the same
/// values back — that is what proves `localStorage` survives process state while
/// `sessionStorage` does not. `JSREX_STATE_DIR` is pinned to a temp dir so the
/// test never touches `$HOME`.
#[test]
fn storage_round_trips_and_persists() {
    let dir = std::env::temp_dir().join(format!("jsrex-storage-engine-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::env::set_var("JSREX_STATE_DIR", &dir);

    run_bounded("web-storage-write", WRITE_JS);
    run_bounded("web-storage-read", READ_JS);
}

const WRITE_JS: &str = r#"
eq(localStorage.length, 0, "starts empty")
eq(localStorage.getItem("missing"), null, "getItem missing returns null")

localStorage.setItem("a", "1")
localStorage.setItem("b", 2)
eq(localStorage.getItem("a"), "1", "getItem returns the stored value")
eq(localStorage.getItem("b"), "2", "setItem stringifies the value")
eq(localStorage.length, 2, "length counts pairs")
eq(localStorage.key(0), "a", "key(0) is the first key")
eq(localStorage.key(1), "b", "key(1) is the second key")
eq(localStorage.key(9), null, "key out of range is null")

eq(localStorage.a, "1", "named property get")
localStorage.c = "3"
eq(localStorage.getItem("c"), "3", "named property set")
ok("a" in localStorage, "named property has")
delete localStorage.c
eq(localStorage.getItem("c"), null, "named property delete removes")
ok(!("c" in localStorage), "named property has after delete")

localStorage.setItem("a", "9")
eq(localStorage.getItem("a"), "9", "setItem overwrites")
localStorage.removeItem("a")
eq(localStorage.getItem("a"), null, "removeItem removes")

sessionStorage.setItem("s", "x")
eq(sessionStorage.getItem("s"), "x", "sessionStorage set/get")
eq(localStorage.getItem("s"), null, "the two stores are separate")

localStorage.setItem("length", "shadow")
ok(typeof localStorage.length === "number", "interface members win over same-named keys")
localStorage.removeItem("length")
eq(localStorage.length, 1, "only the persisted key remains")

const before = localStorage.length
let quotaError = null
try {
  localStorage.setItem("huge", "x".repeat(6 * 1024 * 1024))
} catch (error) {
  quotaError = error
}
ok(quotaError instanceof DOMException && quotaError.name === "QuotaExceededError", "an oversized write throws QuotaExceededError")
eq(localStorage.getItem("huge"), null, "the oversized value was not stored")
eq(localStorage.length, before, "the failed write left no entry")
"#;

const READ_JS: &str = r#"
eq(localStorage.getItem("b"), "2", "localStorage survives a fresh runtime (file-backed)")
eq(localStorage.length, 1, "only the persisted pair is reloaded")
eq(sessionStorage.length, 0, "sessionStorage does not persist")
eq(sessionStorage.getItem("s"), null, "sessionStorage is memory-only")
"#;
