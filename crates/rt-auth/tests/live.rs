//! Live PAM: the ABI end to end against the host's real stack.
//!
//! Ignored by default because it needs `/etc/pam.d/login` and a host PAM
//! configuration. It authenticates a **non-existent** account, so it cannot lock
//! a real user out; the point is that `pam_start`, the conversation plumbing and
//! `pam_end` all survive contact with the real library.
//!
//!     cargo test -p rt-auth --test live -- --ignored

#[test]
#[ignore = "needs a host PAM stack"]
fn an_unknown_user_is_refused_without_a_panic() {
    if !rt_auth::probe() {
        return;
    }
    let secret = rt_auth::Secret::new("definitely-not-the-password");
    let outcome = rt_auth::verify("login", "jsrex-no-such-user", &secret).expect("pam_start");
    assert!(!outcome.ok, "an unknown user must not authenticate");
    assert!(
        matches!(outcome.code, 7 | 10 | 11),
        "expected PAM_AUTH_ERR, PAM_USER_UNKNOWN or PAM_MAXTRIES, got {} ({})",
        outcome.code,
        outcome.name
    );
}
