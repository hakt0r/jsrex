//! Cross-runtime shared signals: the process-wide registry is the only shared
//! state, and a subscriber mirrors an advance on its own tick.

use rt_signals::shared::{self, SharedValue};
use rt_signals::{Signals, Update};

#[test]
fn a_write_on_one_thread_is_mirrored_on_the_others_tick() {
    let name = format!("jsrex-shared-threaded-{}", std::process::id());
    let mut reader = Signals::new();
    let mut watches = Vec::new();

    // The reader opens first, so its `seen` starts at version 0.
    let cell = shared::open(&mut watches, &mut reader, &name, SharedValue::Number(0.0));
    assert_eq!(
        reader.get::<SharedValue>(cell),
        Some(&SharedValue::Number(0.0))
    );

    // A second runtime, on its own OS thread, writes through the same name.
    let writer_name = name.clone();
    std::thread::spawn(move || {
        let mut writer = Signals::new();
        let mut writer_watches = Vec::new();
        shared::open(
            &mut writer_watches,
            &mut writer,
            &writer_name,
            SharedValue::Number(0.0),
        );
        assert_eq!(
            shared::write(&writer_name, SharedValue::Number(5.0)),
            Some(1)
        );
    })
    .join()
    .unwrap();

    shared::sync(&mut watches, &mut reader);
    assert_eq!(
        reader.drain(),
        vec![Update { cell, version: 1 }],
        "the other runtime's write lands in exactly one update"
    );
    assert_eq!(
        reader.get::<SharedValue>(cell),
        Some(&SharedValue::Number(5.0))
    );

    shared::sync(&mut watches, &mut reader);
    assert!(
        reader.drain().is_empty(),
        "a tick with no new write queues nothing"
    );
}

#[test]
fn a_boolean_signal_keeps_its_kind_across_runtimes() {
    let name = format!("jsrex-shared-bool-{}", std::process::id());
    let mut a = Signals::new();
    let mut b = Signals::new();
    let mut a_watches = Vec::new();
    let mut b_watches = Vec::new();

    let a_cell = shared::open(&mut a_watches, &mut a, &name, SharedValue::Bool(false));
    let b_cell = shared::open(&mut b_watches, &mut b, &name, SharedValue::Number(0.0));

    assert_eq!(
        b.get::<SharedValue>(b_cell),
        Some(&SharedValue::Bool(false)),
        "a later opener adopts the first opener's kind"
    );

    assert_eq!(shared::write(&name, SharedValue::Bool(true)), Some(1));
    shared::sync(&mut b_watches, &mut b);
    assert_eq!(b.get::<SharedValue>(b_cell), Some(&SharedValue::Bool(true)));
    assert_eq!(
        a.get::<SharedValue>(a_cell),
        Some(&SharedValue::Bool(false)),
        "A has not ticked yet, so its mirror is unchanged"
    );
}

#[test]
fn a_bytes_signal_mirrors_its_payload() {
    let name = format!("jsrex-shared-bytes-{}", std::process::id());
    let mut reader = Signals::new();
    let mut watches = Vec::new();

    let seed = SharedValue::Frame {
        offset: 256,
        len: 4,
    };
    let cell = shared::open(&mut watches, &mut reader, &name, seed);
    let live = SharedValue::Frame {
        offset: 512,
        len: 4,
    };
    assert_eq!(shared::write(&name, live), Some(1));

    shared::sync(&mut watches, &mut reader);
    assert_eq!(reader.get::<SharedValue>(cell), Some(&live));
}
