use std::io::Write;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;

use super::support::{load_file_into_arena, run, wait_one};
use crate::{ArenaId, BufRef, FdRef, Op, Reactor};

const SLOT: usize = 2048;
const SLOTS: usize = 2;

fn open_recv() -> (Reactor, ArenaId, UnixStream, UnixStream, u64) {
    let r = Reactor::new(64).expect("create reactor");
    let arena = r.register_arena(SLOT, SLOTS).expect("register arena");
    let (client, server) = UnixStream::pair().expect("socketpair");
    let recv_id = r
        .submit(Op::Recv {
            fd: FdRef::raw(server.as_raw_fd()),
        })
        .expect("submit recv");
    (r, arena, client, server, recv_id)
}

async fn cycle(r: &Reactor, client: &mut UnixStream, recv_id: u64, payload: &[u8]) -> BufRef {
    client.write_all(payload).expect("write");
    let c = wait_one(r, recv_id).await;
    assert!(c.result > 0, "recv stalled: result {}", c.result);
    let buf = r.take_refs(recv_id).into_iter().next().expect("one packet");
    assert_eq!(
        &r.arena(buf.arena)[buf.offset as usize..(buf.offset + buf.len) as usize],
        payload
    );
    r.release(buf);
    r.reclaim();
    buf
}

/// Four packets through a two-slot arena only complete if each released slot
/// comes back to the provided-buffer ring: pigeonhole forces reuse.
#[test]
fn a_released_recv_slot_comes_back_to_the_pool() {
    run(async {
        let (r, arena, mut client, _server, recv_id) = open_recv();
        let mut seen = Vec::new();
        for tag in [&b"one"[..], b"two", b"three", b"four"] {
            let buf = cycle(&r, &mut client, recv_id, tag).await;
            seen.push(buf.offset / SLOT as u32);
            assert_eq!(r.arena_slots_in_use(arena), 0, "slot leaked");
        }
        assert!(seen.iter().all(|&s| s < SLOTS as u32), "slot out of range");
        let reused = seen
            .iter()
            .any(|&s| seen.iter().filter(|&&x| x == s).count() > 1);
        assert!(reused, "no slot was handed back out");
    });
}

/// Sustained traffic must not grow arena usage: every cycle returns its slot,
/// so a tiny arena serves an unbounded stream instead of running dry.
#[test]
fn many_cycles_do_not_grow_arena_usage() {
    run(async {
        let (r, arena, mut client, _server, recv_id) = open_recv();
        for i in 0..500u32 {
            let payload = format!("packet-{i}");
            let _ = cycle(&r, &mut client, recv_id, payload.as_bytes()).await;
            assert_eq!(r.arena_slots_in_use(arena), 0, "leak after cycle {i}");
        }
    });
}

/// A parked or closed op that never takes its payload must return the slot to
/// the provided-buffer ring. Every close/pause/timeout unwatches an op that may
/// already own a delivered buffer; leaking one slot per close drains the ring
/// until every `Recv` answers `-ENOBUFS` and the peer's FIN sits in `CLOSE-WAIT`.
#[test]
fn unwatch_releases_a_ref_the_owner_never_took() {
    run(async {
        let (r, arena, mut client, _server, recv_id) = open_recv();
        client.write_all(b"orphan").expect("write");
        let c = wait_one(&r, recv_id).await;
        assert!(c.result > 0, "recv failed: {}", c.result);
        assert_eq!(r.arena_slots_in_use(arena), 1, "payload was delivered");

        r.unwatch_op(recv_id);
        r.reclaim();

        assert_eq!(
            r.arena_slots_in_use(arena),
            0,
            "unwatch dropped the completion but kept its slot"
        );
        assert_eq!(r.ready_refs(), 0, "a ref with no owner stayed in the queue");
    });
}

/// An idle arena is freed outright; the internal recv/statx arenas are refused.
#[test]
fn drop_arena_frees_an_idle_arena() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let recv = r.register_arena(4096, 4).expect("recv arena");
        let spare = r.register_arena(4096, 4).expect("spare arena");
        assert!(!r.drop_arena(0), "the statx arena is internal");
        assert!(!r.drop_arena(recv), "the recv arena is internal");
        assert!(r.arena_exists(spare));
        assert!(r.drop_arena(spare), "an idle arena drops");
        assert!(!r.arena_exists(spare), "its memory is released");
        assert_eq!(r.arena(spare).len(), 0, "the view is now empty");
        assert!(!r.drop_arena(spare), "a dropped arena cannot drop again");
    });
}

/// A drop requested while a view is live is deferred until that view's ref is
/// released, then freed on the next reclaim pass.
#[test]
fn drop_arena_waits_for_a_live_view() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let _recv = r.register_arena(4096, 4).expect("recv arena");
        let spare = r.register_arena(4096, 4).expect("spare arena");
        let view = BufRef {
            arena: spare,
            offset: 0,
            len: 16,
        };
        r.acquire(view);
        assert!(r.drop_arena(spare), "the drop is scheduled");
        assert!(r.arena_exists(spare), "still held by the live view");
        r.reclaim();
        assert!(r.arena_exists(spare), "reclaim must not free a live view");
        r.release(view);
        r.reclaim();
        assert!(!r.arena_exists(spare), "freed once the view is gone");
    });
}

/// Dropping one arena must not disturb the fixed-buffer index of another in
/// flight: reads into a surviving arena still land in the right memory.
#[test]
fn dropping_an_arena_keeps_other_arenas_usable() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let _recv = r.register_arena(4096, 4).expect("recv arena");
        let doomed = r.register_arena(4096, 4).expect("doomed arena");
        let keep = r.register_arena(8192, 4).expect("kept arena");
        assert!(r.drop_arena(doomed));

        let buf = load_file_into_arena(&r, keep, b"still-here").await;
        assert_eq!(
            &r.arena(keep)[buf.offset as usize..(buf.offset + buf.len) as usize],
            b"still-here"
        );
        r.release(buf);
    });
}

/// A double release of an already-freed buffer must not arm the slot twice
/// (which would let two recv completions share one buffer).
#[test]
fn a_second_release_does_not_rearm_the_slot() {
    run(async {
        let (r, arena, mut client, _server, recv_id) = open_recv();
        client.write_all(b"dup").expect("write");
        let _ = wait_one(&r, recv_id).await;
        let buf = r.take_refs(recv_id).into_iter().next().expect("one packet");
        r.release(buf);
        r.release(buf);
        assert_eq!(r.reclaim(), 1, "the slot must be armed exactly once");
        assert_eq!(r.arena_slots_in_use(arena), 0, "no ref underflow");
        let _ = cycle(&r, &mut client, recv_id, b"still-serving").await;
    });
}
