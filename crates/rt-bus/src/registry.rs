//! Members, topics and inboxes, all living inside the shared segment.
//!
//! Every function assumes the caller holds the segment lock.

use std::io;

use crate::alloc;
use crate::frame::Frame;
use crate::layout::{self, Block, Entry, MAX_MEMBERS, MAX_TOPICS, NONE, TOPIC_BYTES};
use crate::segment::Segment;

/// Identifies one runtime's membership on the bus.
pub type MemberId = u32;

pub(crate) fn join(seg: &Segment) -> io::Result<MemberId> {
    reap(seg);
    let header = seg.header();
    // SAFETY: the caller holds the lock; `member` is a valid index.
    unsafe {
        for member in 0..MAX_MEMBERS {
            if (*header).member_state[member] != 0 {
                continue;
            }
            (*header).member_state[member] = 1;
            (*header).member_pid[member] = libc::getpid();
            (*header).member_topics[member] = [0; 4];
            (*header).member_inbox_head[member] = 0;
            (*header).member_inbox_tail[member] = 0;
            (*header).member_held_head[member] = 0;
            (*header).member_held_tail[member] = 0;
            return Ok(member as MemberId);
        }
    }
    Err(io::Error::other(
        "rt:bus: the segment is full (no free member slot)",
    ))
}

pub(crate) fn leave(seg: &Segment, id: MemberId) {
    let member = id as usize;
    if member >= MAX_MEMBERS {
        return;
    }
    clear(seg, member);
}

pub(crate) fn subscribe(seg: &Segment, id: MemberId, topic: &str) -> io::Result<()> {
    let member = member_of(id)?;
    if !live(seg, member) {
        return Err(no_member());
    }
    let topic = topic_id_or_create(seg, topic)?;
    let header = seg.header();
    let (word, bit) = (topic as usize / 64, 1u64 << (topic % 64));
    // SAFETY: the lock is held and both indices are in range.
    unsafe { (*header).member_topics[member][word] |= bit };
    Ok(())
}

pub(crate) fn unsubscribe(seg: &Segment, id: MemberId, topic: &str) -> io::Result<()> {
    let member = member_of(id)?;
    let Some(topic) = topic_id(seg, topic.as_bytes()) else {
        return Ok(());
    };
    let header = seg.header();
    let (word, bit) = (topic as usize / 64, 1u64 << (topic % 64));
    // SAFETY: the lock is held and both indices are in range.
    unsafe { (*header).member_topics[member][word] &= !bit };
    Ok(())
}

/// Copy `bytes` into one block and hand a frame to every subscriber of `topic`.
pub(crate) fn publish(seg: &Segment, topic: &str, bytes: &[u8]) -> usize {
    let Some(topic) = topic_id(seg, topic.as_bytes()) else {
        return 0;
    };
    let targets = subscribers(seg, topic);
    let count = targets.iter().filter(|target| **target).count();
    if count == 0 {
        return 0;
    }
    let header = seg.header();
    let Some(offset) = alloc::alloc(seg, bytes) else {
        // SAFETY: the lock is held.
        unsafe { (*header).dropped += 1 };
        return 0;
    };
    let len = bytes.len() as u32;
    for (member, target) in targets.iter().enumerate() {
        if !target {
            continue;
        }
        let entry = Entry {
            topic,
            _pad: 0,
            offset,
            len,
            _pad2: 0,
        };
        push(seg, member, entry);
    }
    alloc::release(seg, offset);
    count
}

/// Drain this member's inbox, releasing whatever it drained on the previous
/// tick. Frames are views valid until the next drain or an explicit release.
pub(crate) fn drain(seg: &Segment, id: MemberId) -> Vec<(String, Frame)> {
    let member = id as usize;
    if member >= MAX_MEMBERS || !live(seg, member) {
        return Vec::new();
    }
    release_held(seg, member);
    let header = seg.header();
    let mut arrivals = Vec::new();
    // SAFETY: the lock is held; ring counters bound every slot used below.
    unsafe {
        let head = (*header).member_inbox_head[member];
        let tail = (*header).member_inbox_tail[member];
        let mut held = 0u32;
        for counter in head..tail {
            let entry =
                *(seg.at::<Entry>(layout::ring_slot(layout::ring_base(member, false), counter)));
            *(seg.at::<Entry>(layout::ring_slot(layout::ring_base(member, true), held))) = entry;
            held += 1;
            arrivals.push((
                topic_name(seg, entry.topic),
                Frame {
                    offset: entry.offset,
                    len: entry.len,
                },
            ));
        }
        (*header).member_held_head[member] = 0;
        (*header).member_held_tail[member] = held;
        (*header).member_inbox_head[member] = 0;
        (*header).member_inbox_tail[member] = 0;
    }
    arrivals
}

/// Release one drained frame early. A stale or repeated release is a no-op.
pub(crate) fn release(seg: &Segment, id: MemberId, frame: Frame) -> bool {
    let member = id as usize;
    if member >= MAX_MEMBERS || !live(seg, member) {
        return false;
    }
    let header = seg.header();
    // SAFETY: the lock is held; the held ring bounds every slot read.
    unsafe {
        let head = (*header).member_held_head[member];
        let tail = (*header).member_held_tail[member];
        for counter in head..tail {
            let entry =
                seg.at::<Entry>(layout::ring_slot(layout::ring_base(member, true), counter));
            if (*entry).offset == frame.offset && (*entry).len == frame.len {
                (*entry).offset = NONE;
                alloc::release(seg, frame.offset);
                return true;
            }
        }
    }
    false
}

/// `(published, dropped, free blocks)` for the whole segment.
pub(crate) fn stats(seg: &Segment) -> (u64, u64, usize) {
    let header = seg.header();
    let mut free = 0usize;
    // SAFETY: the lock is held; the walk is bounded by the block counts, so a
    // corrupt free list cannot spin here.
    unsafe {
        for class in 0..layout::CLASSES {
            let mut index = (*header).class_free[class];
            let mut steps = 0;
            while index != NONE && steps < layout::geometry().blocks[class] {
                free += 1;
                steps += 1;
                let block = seg.at::<Block>(layout::block_start(class, index as usize));
                index = (*block).next;
            }
        }
        ((*header).published, (*header).dropped, free)
    }
}

/// Release everything a dead process's members still hold.
pub(crate) fn reap(seg: &Segment) {
    // SAFETY: `getpid` is a pure syscall wrapper.
    let own = unsafe { libc::getpid() };
    for member in 0..MAX_MEMBERS {
        let header = seg.header();
        // SAFETY: the lock is held and `member` is in range.
        let (state, pid) =
            unsafe { ((*header).member_state[member], (*header).member_pid[member]) };
        if state == 0 || pid == own || pid <= 0 || alive(pid) {
            continue;
        }
        clear(seg, member);
    }
}

/// Whether this member has an arrival waiting.
pub(crate) fn has_arrivals(seg: &Segment, id: MemberId) -> bool {
    let member = id as usize;
    if member >= MAX_MEMBERS || !live(seg, member) {
        return false;
    }
    let header = seg.header();
    // SAFETY: the lock is held and `member` is in range.
    unsafe { (*header).member_inbox_head[member] != (*header).member_inbox_tail[member] }
}

/// Whether this member subscribes to any topic. A subscriber keeps its runtime's
/// loop alive; a publisher-only member does not.
pub(crate) fn subscribed(seg: &Segment, id: MemberId) -> bool {
    let member = id as usize;
    if member >= MAX_MEMBERS || !live(seg, member) {
        return false;
    }
    let header = seg.header();
    // SAFETY: the lock is held and `member` is in range.
    unsafe {
        (*header).member_topics[member]
            .iter()
            .any(|word| *word != 0)
    }
}

fn alive(pid: libc::pid_t) -> bool {
    // SAFETY: signal 0 only probes for existence; it delivers nothing.
    let rc = unsafe { libc::kill(pid, 0) };
    if rc == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

fn clear(seg: &Segment, member: usize) {
    release_held(seg, member);
    let header = seg.header();
    // SAFETY: the lock is held and `member` is in range.
    unsafe {
        let head = (*header).member_inbox_head[member];
        let tail = (*header).member_inbox_tail[member];
        for counter in head..tail {
            let entry =
                seg.at::<Entry>(layout::ring_slot(layout::ring_base(member, false), counter));
            if (*entry).offset != NONE {
                alloc::release(seg, (*entry).offset);
            }
        }
        (*header).member_state[member] = 0;
        (*header).member_pid[member] = 0;
        (*header).member_topics[member] = [0; 4];
        (*header).member_inbox_head[member] = 0;
        (*header).member_inbox_tail[member] = 0;
        (*header).member_held_head[member] = 0;
        (*header).member_held_tail[member] = 0;
    }
}

fn release_held(seg: &Segment, member: usize) {
    let header = seg.header();
    // SAFETY: the lock is held and `member` is in range.
    unsafe {
        let head = (*header).member_held_head[member];
        let tail = (*header).member_held_tail[member];
        for counter in head..tail {
            let entry =
                seg.at::<Entry>(layout::ring_slot(layout::ring_base(member, true), counter));
            if (*entry).offset != NONE {
                alloc::release(seg, (*entry).offset);
                (*entry).offset = NONE;
            }
        }
        (*header).member_held_head[member] = 0;
        (*header).member_held_tail[member] = 0;
    }
}

fn push(seg: &Segment, member: usize, entry: Entry) {
    let header = seg.header();
    // SAFETY: the lock is held and `member` is in range; the ring keeps at most
    // `INBOX_CAP` entries, so the dropped slot and the new slot are the same one.
    unsafe {
        let head = (*header).member_inbox_head[member];
        let mut tail = (*header).member_inbox_tail[member];
        let mut dropped = None;
        if tail - head >= layout::INBOX_CAP as u32 {
            let oldest = seg.at::<Entry>(layout::ring_slot(layout::ring_base(member, false), head));
            dropped = Some(*oldest);
            (*header).member_inbox_head[member] = head + 1;
        }
        if alloc::retain(seg, entry.offset).is_none() {
            return;
        }
        let slot = seg.at::<Entry>(layout::ring_slot(layout::ring_base(member, false), tail));
        *slot = entry;
        tail += 1;
        (*header).member_inbox_tail[member] = tail;
        if let Some(old) = dropped {
            if old.offset != NONE {
                alloc::release(seg, old.offset);
            }
            (*header).dropped += 1;
        }
    }
}

fn subscribers(seg: &Segment, topic: u16) -> [bool; MAX_MEMBERS] {
    let header = seg.header();
    let (word, bit) = (topic as usize / 64, 1u64 << (topic % 64));
    let mut targets = [false; MAX_MEMBERS];
    // SAFETY: the lock is held and both indices are in range.
    unsafe {
        for member in 0..MAX_MEMBERS {
            if (*header).member_state[member] != 0
                && (*header).member_topics[member][word] & bit != 0
            {
                targets[member] = true;
            }
        }
    }
    targets
}

fn topic_id(seg: &Segment, name: &[u8]) -> Option<u16> {
    if name.is_empty() || name.len() > TOPIC_BYTES {
        return None;
    }
    let header = seg.header();
    // SAFETY: the lock is held; every index is in range.
    unsafe {
        for id in 0..MAX_TOPICS {
            if (*header).topic_live[id] == 0 {
                continue;
            }
            let stored = std::slice::from_raw_parts(
                std::ptr::addr_of!((*header).topic_name[id]) as *const u8,
                TOPIC_BYTES,
            );
            if &stored[..name.len()] != name {
                continue;
            }
            if name.len() == TOPIC_BYTES || stored[name.len()] == 0 {
                return Some(id as u16);
            }
        }
    }
    None
}

fn topic_id_or_create(seg: &Segment, name: &str) -> io::Result<u16> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > TOPIC_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("rt:bus: topic names are 1..={TOPIC_BYTES} bytes"),
        ));
    }
    if let Some(id) = topic_id(seg, bytes) {
        return Ok(id);
    }
    if let Some(id) = claim(seg, bytes) {
        return Ok(id);
    }
    reclaim(seg);
    claim(seg, bytes).ok_or_else(topics_exhausted)
}

fn claim(seg: &Segment, bytes: &[u8]) -> Option<u16> {
    let header = seg.header();
    // SAFETY: the lock is held; the slot is claimed before it is written, and
    // the name fits `TOPIC_BYTES`.
    unsafe {
        for id in 0..MAX_TOPICS {
            if (*header).topic_live[id] != 0 {
                continue;
            }
            let slot = std::ptr::addr_of_mut!((*header).topic_name[id]) as *mut u8;
            std::ptr::write_bytes(slot, 0, TOPIC_BYTES);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), slot, bytes.len());
            (*header).topic_live[id] = 1;
            return Some(id as u16);
        }
    }
    None
}

/// Free every topic slot no member subscribes to and no queued frame names.
///
/// Only sound under the segment lock: the topic table and every ring write are
/// serialized against other processes, so no subscriber can appear between the
/// scan and the clear, and an undelivered frame is still an entry in a member's
/// inbox or held ring at that moment.
fn reclaim(seg: &Segment) {
    let referenced = referenced_topics(seg);
    let header = seg.header();
    for id in 0..MAX_TOPICS {
        let bit = 1u64 << (id % 64);
        // SAFETY: the lock is held and `id` is in range.
        unsafe {
            if (*header).topic_live[id] != 0 && referenced[id / 64] & bit == 0 {
                (*header).topic_live[id] = 0;
            }
        }
    }
}

fn referenced_topics(seg: &Segment) -> [u64; MAX_TOPICS / 64] {
    let header = seg.header();
    let mut referenced = [0u64; MAX_TOPICS / 64];
    // SAFETY: the lock is held; every member index and ring counter comes from
    // the validated layout.
    unsafe {
        for member in 0..MAX_MEMBERS {
            let subscribed = (*header).member_topics[member];
            for (word, bits) in subscribed.iter().enumerate() {
                referenced[word] |= *bits;
            }
            let inbox = (
                (*header).member_inbox_head[member],
                (*header).member_inbox_tail[member],
            );
            let held = (
                (*header).member_held_head[member],
                (*header).member_held_tail[member],
            );
            mark_ring(seg, &mut referenced, member, false, inbox);
            mark_ring(seg, &mut referenced, member, true, held);
        }
    }
    referenced
}

fn mark_ring(
    seg: &Segment,
    referenced: &mut [u64; MAX_TOPICS / 64],
    member: usize,
    held: bool,
    (head, tail): (u32, u32),
) {
    let base = layout::ring_base(member, held);
    for counter in head..tail {
        // SAFETY: the lock is held; the ring keeps at most `INBOX_CAP` live
        // slots, so the counter's modulo is inside `base`'s ring.
        let entry = unsafe { *(seg.at::<Entry>(layout::ring_slot(base, counter))) };
        let topic = entry.topic as usize;
        if entry.offset == NONE || topic >= MAX_TOPICS {
            continue;
        }
        referenced[topic / 64] |= 1u64 << (topic % 64);
    }
}

fn topics_exhausted() -> io::Error {
    io::Error::other(format!(
        "rt:bus: all {MAX_TOPICS} topic slots are in use; a slot frees once no member subscribes and no queued frame names it"
    ))
}

fn topic_name(seg: &Segment, id: u16) -> String {
    let header = seg.header();
    // SAFETY: the lock is held and `id` comes from an entry the bus wrote.
    let bytes = unsafe { (*header).topic_name[id as usize] };
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(TOPIC_BYTES);
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn live(seg: &Segment, member: usize) -> bool {
    let header = seg.header();
    // SAFETY: `member` was checked against `MAX_MEMBERS`.
    unsafe { (*header).member_state[member] != 0 }
}

fn member_of(id: MemberId) -> io::Result<usize> {
    let member = id as usize;
    if member < MAX_MEMBERS {
        Ok(member)
    } else {
        Err(no_member())
    }
}

fn no_member() -> io::Error {
    io::Error::other("rt:bus: this runtime is not on the bus (call op_bus_join first)")
}
