use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::server::ServeConfig;
use crate::CertIdentity;

use super::{cert_der, identity_for, probe, probe_cert, serve_probe, trust_store};

/// SNI selects a distinct certificate per hostname, and unknown names fall back
/// to the configured default. The client always dials `127.0.0.1`; only the SNI
/// name (and certificate match) changes.
#[test]
fn sni_selects_the_certificate_by_hostname() {
    let (ca, ka) = identity_for("a.example");
    let (cb, kb) = identity_for("b.example");
    let (cc, kc) = identity_for("c.example"); // the default, not an SNI entry

    let config = ServeConfig::on_port(0)
        .tls_identities(vec![
            CertIdentity::new(["a.example"], ca.clone(), ka.clone()),
            CertIdentity::new(["b.example"], cb.clone(), kb.clone()),
        ])
        .tls_default(cc.clone(), kc.clone());

    let stop = Arc::new(AtomicBool::new(false));
    let (addr, handle) = serve_probe(config, Arc::clone(&stop));

    let der_a = cert_der(&ca);
    let der_b = cert_der(&cb);
    let der_c = cert_der(&cc);
    let trust_all = trust_store(&[&ca, &cb, &cc]);

    let pa = probe(addr, trust_all.clone(), "a.example").expect("probe a.example");
    let pb = probe(addr, trust_all.clone(), "b.example").expect("probe b.example");
    let pc = probe(addr, trust_all.clone(), "c.example").expect("probe c.example (default)");

    assert_eq!(pa[0], der_a, "SNI a.example must present a's certificate");
    assert_eq!(pb[0], der_b, "SNI b.example must present b's certificate");
    assert_ne!(
        pa[0], pb[0],
        "distinct SNI names must negotiate distinct certs"
    );
    assert_eq!(
        pc[0], der_c,
        "an unknown name must fall back to the default cert"
    );

    // A client that trusts only b's cert must reject a's offering: proof the
    // server really presented a different cert for `a.example`.
    let trust_b = trust_store(&[&cb]);
    assert!(
        probe(addr, trust_b, "a.example").is_err(),
        "a.example's cert is not in a store trusting only b.example"
    );

    stop.store(true, Ordering::SeqCst);
    handle.join().unwrap();
}

/// With only a default identity and no SNI entries, every name gets the default
/// (the plain single-certificate case still works).
#[test]
fn default_identity_serves_every_name() {
    let (c, k) = identity_for("only.example");
    let config = ServeConfig::on_port(0).tls(c.clone(), k.clone());
    let stop = Arc::new(AtomicBool::new(false));
    let (addr, handle) = serve_probe(config, Arc::clone(&stop));

    let der = cert_der(&c);
    let trust = trust_store(&[&c]);
    let got = probe(addr, trust, "only.example").expect("probe default");
    assert_eq!(got[0], der);

    stop.store(true, Ordering::SeqCst);
    handle.join().unwrap();
}

/// Wildcard SNI: `*.example.com` matches exactly one label and never the apex;
/// an exact entry beats the wildcard; unknown names fall back to the default;
/// matching is case-insensitive.
#[test]
fn wildcard_sni_matching() {
    let (cw, kw) = identity_for("*.example.com");
    let (capex, kapex) = identity_for("example.com");
    let (cdef, kdef) = identity_for("default.test");

    let config = ServeConfig::on_port(0)
        .tls_identities(vec![
            CertIdentity::new(["*.example.com"], cw.clone(), kw.clone()),
            CertIdentity::new(["example.com"], capex.clone(), kapex.clone()),
        ])
        .tls_default(cdef.clone(), kdef.clone());

    let stop = Arc::new(AtomicBool::new(false));
    let (addr, handle) = serve_probe(config, Arc::clone(&stop));

    let der_w = cert_der(&cw);
    let der_apex = cert_der(&capex);
    let der_def = cert_der(&cdef);

    // `*.example.com` matches a single label ...
    assert_eq!(probe_cert(addr, "a.example.com").unwrap()[0], der_w);
    // ... case-insensitively ...
    assert_eq!(probe_cert(addr, "A.EXAMPLE.COM").unwrap()[0], der_w);
    // ... but not two labels ...
    assert_eq!(probe_cert(addr, "a.b.example.com").unwrap()[0], der_def);
    // ... and never the apex.
    assert_eq!(
        probe_cert(addr, "example.com").unwrap()[0],
        der_apex,
        "exact beats wildcard"
    );
    // Unknown names fall back to the default.
    assert_eq!(probe_cert(addr, "nope.test").unwrap()[0], der_def);

    stop.store(true, Ordering::SeqCst);
    handle.join().unwrap();
}
