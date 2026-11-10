//! End-to-end `rt:desktop` tests.
//!
//! These touch the real display / session bus, so they **skip gracefully** on a
//! headless machine: an unavailable clipboard, portal, or notification service
//! is reported and the test returns without failing the suite.

use rt_os::desktop;

fn skipped(what: &str, error: std::io::Error) {
    eprintln!("skipping {what}: {error}");
}

#[test]
fn clipboard_round_trips_or_skips() {
    let previous = desktop::read_text().ok();
    let text = "jsrex clipboard round-trip";
    if let Err(error) = desktop::write_text(text) {
        return skipped("clipboard write (no display?)", error);
    }
    let read = desktop::read_text();
    if let Some(previous) = previous {
        let _ = desktop::write_text(&previous);
    }
    match read {
        Ok(read) => assert_eq!(read, text, "clipboard did not round-trip"),
        Err(error) => skipped("clipboard read (no display?)", error),
    }
}

#[test]
fn notify_skips_when_headless() {
    match desktop::notify("jsrex", "rt:desktop notify smoke test") {
        Ok(()) => {}
        Err(error) => skipped("notify (no session bus?)", error),
    }
}
