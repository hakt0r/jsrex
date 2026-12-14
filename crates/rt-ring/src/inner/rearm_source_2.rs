use super::*;

/// Re-arm a buffer source's freed slots in one pass. Slots freed into
/// `scratch` are handed back to the provided-buffer ring with a single tail
/// advance (no syscall on the ring-mapped path); a source with no arena or an
/// empty scratch clears and returns 0.
pub(crate) fn rearm_source(
    ring: &mut IoUring,
    source: &mut Option<RecvSource>,
    scratch: &mut Vec<u16>,
    arenas: &[Option<Arena>],
) -> usize {
    if scratch.is_empty() {
        return 0;
    }
    let base = source
        .as_ref()
        .and_then(|s| arenas.get(s.arena() as usize).and_then(Option::as_ref))
        .map(|a| a.mem.as_ptr());
    let Some(base) = base else {
        scratch.clear();
        return 0;
    };
    let n = scratch.len();
    if let Some(source) = source.as_mut() {
        let _ = source.rearm(ring, base, scratch);
    }
    scratch.clear();
    n
}


pub(crate) fn pool_bytes(pool: &[PooledArena]) -> usize {
    pool.iter().map(|p| arena_bytes(p.slot, p.count)).sum()
}


pub(crate) fn arena_bytes(slot: usize, count: usize) -> usize {
    slot.saturating_mul(count)
}


/// A registered-buffer placeholder for a dropped arena's fixed-buffer slot, so a
/// drop never shifts the index of any live arena.
pub(crate) fn dummy_iovec() -> libc::iovec {
    static DUMMY: [u8; 1] = [0];
    libc::iovec {
        iov_base: DUMMY.as_ptr() as *mut libc::c_void,
        iov_len: DUMMY.len(),
    }
}
