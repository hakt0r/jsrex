use super::*;

#[test]
pub(crate) fn watch_read_parks_instead_of_busy_looping() {
    run(async {
        // A private directory: the parent-directory watch then sees no churn
        // from sibling tests, so an immediate `wait` return can only mean the
        // ring read failed to park.
        let dir = temp_dir("park");
        let path = dir.join("watched");
        std::fs::write(&path, b"x").expect("seed");
        std::thread::sleep(Duration::from_millis(20));

        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let mut signals = Signals::new();
        let mut fs = FileSignal::new(reactor.clone(), &mut signals, &path).expect("watch");
        pump_until_update(&reactor, &mut fs, &mut signals).await;

        // With the watch armed and nothing changing, `wait` must actually
        // block. If the ring read completed with -EAGAIN immediately, the tick
        // loop would spin at 100% CPU, returning from `wait` near-instantly
        // every iteration. A single delayed filesystem event may legitimately
        // wake one wait, so count immediate returns across a window.
        let start = Instant::now();
        let mut immediate = 0u32;
        let mut iters = 0u32;
        while start.elapsed() < Duration::from_millis(200) {
            let t = Instant::now();
            reactor.wait(Duration::from_millis(20)).await.expect("wait");
            iters += 1;
            if t.elapsed() < Duration::from_millis(1) {
                immediate += 1;
            }
            fs.poll(&mut signals);
            signals.drain();
        }
        assert!(
            immediate <= 2,
            "wait returned immediately {immediate}/{iters} times => busy loop"
        );

        fs.close();
        let _ = std::fs::remove_dir_all(&dir);
    });
}


#[test]
pub(crate) fn env_signal_reports_a_value() {
    let key = format!("JSREX_IO_TEST_ENV_{}", std::process::id());

    std::env::set_var(&key, "one");
    let mut signals = Signals::new();
    let mut env = EnvSignal::new(&mut signals, key.as_str());
    assert_eq!(
        env.value(&signals),
        Some(&std::ffi::OsString::from("one")),
        "seeded from the current environment"
    );

    assert!(!env.refresh(&mut signals));
    assert!(signals.drain().is_empty());

    std::env::set_var(&key, "two");
    assert!(env.refresh(&mut signals));
    assert_eq!(signals.drain().len(), 1);
    assert_eq!(env.value(&signals), Some(&std::ffi::OsString::from("two")));

    std::env::remove_var(&key);
    assert!(env.refresh(&mut signals));
    assert_eq!(signals.drain().len(), 1);
    assert_eq!(env.value(&signals), None);
}
