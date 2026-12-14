use super::*;

pub(crate) fn claim(seg: &Segment, bytes: &[u8]) -> Option<u16> {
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
pub(crate) fn reclaim(seg: &Segment) {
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


pub(crate) fn referenced_topics(seg: &Segment) -> [u64; MAX_TOPICS / 64] {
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


pub(crate) fn mark_ring(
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


pub(crate) fn topics_exhausted() -> io::Error {
    io::Error::other(format!(
        "rt:bus: all {MAX_TOPICS} topic slots are in use; a slot frees once no member subscribes and no queued frame names it"
    ))
}


pub(crate) fn topic_name(seg: &Segment, id: u16) -> String {
    let header = seg.header();
    // SAFETY: the lock is held and `id` comes from an entry the bus wrote.
    let bytes = unsafe { (*header).topic_name[id as usize] };
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(TOPIC_BYTES);
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}


pub(crate) fn live(seg: &Segment, member: usize) -> bool {
    let header = seg.header();
    // SAFETY: `member` was checked against `MAX_MEMBERS`.
    unsafe { (*header).member_state[member] != 0 }
}


pub(crate) fn member_of(id: MemberId) -> io::Result<usize> {
    let member = id as usize;
    if member < MAX_MEMBERS {
        Ok(member)
    } else {
        Err(no_member())
    }
}


pub(crate) fn no_member() -> io::Error {
    io::Error::other("rt:bus: this runtime is not on the bus (call op_bus_join first)")
}
