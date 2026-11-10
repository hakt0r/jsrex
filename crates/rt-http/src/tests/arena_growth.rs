use std::sync::Arc;

use rt_ring::Reactor;

use crate::arena::SlotArena;

const SLOT: usize = 64;
const CAPACITY: usize = 4;

fn pattern(slot: u32) -> u8 {
    (slot as u8).wrapping_mul(37).wrapping_add(11)
}

fn alloc_chunk(arena: &mut SlotArena) -> Vec<u32> {
    (0..CAPACITY as u32)
        .map(|_| arena.alloc().expect("free slot in chunk"))
        .collect()
}

#[test]
fn growth_spans_chunks_and_recycles_every_slot() {
    let reactor = Arc::new(Reactor::new(64).expect("reactor"));
    let mut arena = SlotArena::new(Arc::clone(&reactor), SLOT, CAPACITY).expect("arena");

    let first = alloc_chunk(&mut arena);
    assert_eq!(arena.alloc(), None);
    assert!(arena.grow(2));
    let second = alloc_chunk(&mut arena);
    assert_eq!(arena.alloc(), None);
    assert!(!arena.grow(2), "cap must stop further registration");

    let all: Vec<u32> = first.iter().chain(&second).copied().collect();
    assert_eq!(all.iter().max().copied(), Some((2 * CAPACITY - 1) as u32));
    assert_ne!(
        arena.buf_ref(first[0], 0, 1).arena,
        arena.buf_ref(second[0], 0, 1).arena,
        "chunks must be distinct registered arenas"
    );

    for &slot in &all {
        arena.write_at(slot, 0, &[pattern(slot); SLOT]);
    }
    for &slot in &all {
        assert_eq!(arena.slot_mut(slot), &[pattern(slot); SLOT]);
        let view = arena.buf_ref(slot, 0, SLOT);
        let bytes = &reactor.arena(view.arena)[view.offset as usize..][..SLOT];
        assert_eq!(bytes, &[pattern(slot); SLOT]);
    }

    for &slot in &all {
        arena.free(slot);
    }
    let mut recycled: Vec<u32> = (0..2 * CAPACITY)
        .map(|_| arena.alloc().expect("recycled slot"))
        .collect();
    recycled.sort_unstable();
    assert_eq!(recycled, (0..(2 * CAPACITY) as u32).collect::<Vec<_>>());

    for &slot in &recycled {
        arena.write_at(slot, 0, &[!pattern(slot); SLOT]);
    }
    for &slot in &recycled {
        assert_eq!(arena.slot_mut(slot), &[!pattern(slot); SLOT]);
    }
}
