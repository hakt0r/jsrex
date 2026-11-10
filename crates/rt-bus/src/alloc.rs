//! The size-class allocator inside the segment.
//!
//! Every function here assumes the caller holds the segment lock
//! ([`crate::segment::Segment::lock`]); none of them takes it.

use crate::layout::{self, Block, BLOCK_HDR, CLASSES, FREE, LIVE, NONE};
use crate::segment::Segment;

/// Copy `bytes` into a free block and return the payload offset, with one
/// reference held by the allocator.
pub(crate) fn alloc(seg: &Segment, bytes: &[u8]) -> Option<u32> {
    let class = layout::class_for(bytes.len())?;
    let header = seg.header();
    // SAFETY: the caller holds the lock, so every field below is exclusively
    // ours; offsets come from the validated geometry.
    unsafe {
        let index = (*header).class_free[class];
        if index == NONE {
            return None;
        }
        let at = layout::block_start(class, index as usize);
        let block = seg.at::<Block>(at);
        (*header).class_free[class] = (*block).next;
        (*block).next = NONE;
        (*block).refs = 1;
        (*block).len = bytes.len() as u32;
        (*block).class = class as u16;
        (*block).state = LIVE;
        (*header).published += 1;
        let payload = seg.base().add(at + BLOCK_HDR);
        // `copy` (not `copy_nonoverlapping`): a publisher may re-publish a view
        // of an earlier frame, and those ranges can overlap.
        std::ptr::copy(bytes.as_ptr(), payload, bytes.len());
        Some(payload_offset(class, index as usize) as u32)
    }
}

/// Take one more reference on a live block.
pub(crate) fn retain(seg: &Segment, offset: u32) -> Option<u32> {
    let (class, index) = layout::block_at(offset)?;
    let block = seg.at::<Block>(layout::block_start(class, index));
    // SAFETY: the offset resolved to a block start; the caller holds the lock.
    unsafe {
        if (*block).state != LIVE {
            return None;
        }
        (*block).refs = (*block).refs.saturating_add(1);
        Some((*block).len)
    }
}

/// Drop one reference; the block returns to its class's free list at zero.
/// A stale offset, or a second release, is a no-op.
pub(crate) fn release(seg: &Segment, offset: u32) {
    let Some((class, index)) = layout::block_at(offset) else {
        return;
    };
    let block = seg.at::<Block>(layout::block_start(class, index));
    // SAFETY: as above; `state` guards against freeing one block twice.
    unsafe {
        if (*block).state != LIVE {
            return;
        }
        if (*block).refs > 1 {
            (*block).refs -= 1;
            return;
        }
        (*block).refs = 0;
        (*block).len = 0;
        (*block).state = FREE;
        let header = seg.header();
        (*block).next = (*header).class_free[class];
        (*header).class_free[class] = index as u32;
    }
}

/// Rebuild every free list from the member rings.
///
/// Runs after the robust mutex reports `EOWNERDEAD`: the dead holder may have
/// left the free lists mid-update and blocks allocated but never delivered.
/// Reachability from **live** members' inbox and held rings is the truth; every
/// block not reachable becomes free.
pub(crate) fn rebuild(seg: &Segment) {
    let header = seg.header();
    // SAFETY: the caller holds the (recovered) lock, and every offset is derived
    // from the validated geometry.
    unsafe {
        for class in 0..CLASSES {
            (*header).class_free[class] = NONE;
            for index in 0..layout::geometry().blocks[class] {
                let block = seg.at::<Block>(layout::block_start(class, index as usize));
                (*block).refs = 0;
                (*block).state = FREE;
                (*block).next = NONE;
            }
        }
        reachable_members(seg, &mut |offset, _| {
            let _ = retain(seg, offset);
        });
        for class in 0..CLASSES {
            for index in (0..layout::geometry().blocks[class]).rev() {
                let block = seg.at::<Block>(layout::block_start(class, index as usize));
                if (*block).state == LIVE {
                    continue;
                }
                (*block).next = (*header).class_free[class];
                (*header).class_free[class] = index;
            }
        }
    }
}

/// Call `visit` for every entry in a live member's inbox and held rings.
///
/// # Safety
///
/// The caller must hold the segment lock.
pub(crate) unsafe fn reachable_members(seg: &Segment, visit: &mut dyn FnMut(u32, u32)) {
    let header = seg.header();
    for member in 0..layout::MAX_MEMBERS {
        if unsafe { (*header).member_state[member] } == 0 {
            continue;
        }
        for held in [false, true] {
            let base = layout::ring_base(member, held);
            let (head, tail) = ring_range(header, member, !held);
            for counter in head..tail {
                let entry = seg.at::<layout::Entry>(layout::ring_slot(base, counter));
                let offset = unsafe { (*entry).offset };
                if offset != NONE {
                    visit(offset, member as u32);
                }
            }
        }
    }
}

fn ring_range(header: *mut layout::Header, member: usize, inbox: bool) -> (u32, u32) {
    // SAFETY: `header` points at the mapped header; `member` is in range.
    unsafe {
        if inbox {
            (
                (*header).member_inbox_head[member],
                (*header).member_inbox_tail[member],
            )
        } else {
            (
                (*header).member_held_head[member],
                (*header).member_held_tail[member],
            )
        }
    }
}

fn payload_offset(class: usize, index: usize) -> usize {
    layout::block_start(class, index) + BLOCK_HDR
}
