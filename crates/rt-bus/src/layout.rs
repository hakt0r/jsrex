//! The segment format: one fixed layout every process maps at the same offsets.
//!
//! ```text
//! [ header ][ inbox rings ][ held rings ][ size-class blocks ... ]
//! ```
//!
//! The header holds the allocator's per-class free-list heads, the member table,
//! the topic table, and one **process-shared robust mutex** that guards all of
//! it. Payload blocks are laid out per size class, so a frame is an `(offset,
//! len)` pair and a block is always derived from its offset — no pointers cross
//! a process boundary.

use std::mem::size_of;
use std::sync::OnceLock;

pub const MAGIC: u64 = 0x6a73_7265_785f_6275;
pub const VERSION: u32 = 2;

/// Members one segment can hold across all processes.
pub const MAX_MEMBERS: usize = 64;
/// Topics one segment can hold.
pub const MAX_TOPICS: usize = 256;
/// Bytes of a topic name; longer names are rejected, never truncated.
pub const TOPIC_BYTES: usize = 48;
/// Arrivals (and separately held frames) per member before the oldest is dropped.
pub const INBOX_CAP: usize = 256;

/// Payload byte sizes of the size classes, smallest first.
pub const CLASS_BYTES: [usize; 7] = [256, 1024, 4096, 16_384, 65_536, 262_144, 1_048_576];
/// Blocks per size class.
pub const CLASS_BLOCKS: [u32; 7] = [8192, 4096, 2048, 512, 64, 16, 2];

/// The largest payload a single frame can carry.
pub const MAX_PAYLOAD: usize = CLASS_BYTES[CLASS_BYTES.len() - 1];

pub const CLASSES: usize = CLASS_BYTES.len();

/// A free-list terminator and an empty ring slot.
pub const NONE: u32 = u32::MAX;

/// Per-block bookkeeping, immediately before its payload.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Block {
    pub refs: u32,
    pub next: u32,
    pub len: u32,
    pub class: u16,
    /// 0 = free, 1 = live. A double release cannot free a block twice.
    pub state: u16,
}

pub const FREE: u16 = 0;
pub const LIVE: u16 = 1;

pub const BLOCK_HDR: usize = size_of::<Block>();

/// One arrival or held frame in a member's ring.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Entry {
    pub topic: u16,
    pub _pad: u16,
    pub offset: u32,
    pub len: u32,
    pub _pad2: u32,
}

/// An opaque glibc/musl `pthread_mutex_t` (40 bytes on every Linux target we
/// build for; the extra 8 keep the alignment room we need).
#[repr(C, align(8))]
pub struct Mutex {
    pub bytes: [u8; 48],
}

#[repr(C)]
pub struct Header {
    pub magic: u64,
    pub version: u32,
    pub segment_len: u32,
    pub data_start: u32,
    pub _pad: u32,
    pub published: u64,
    pub dropped: u64,
    pub class_stride: [u32; CLASSES],
    pub class_start: [u32; CLASSES],
    pub class_free: [u32; CLASSES],
    pub member_pid: [i32; MAX_MEMBERS],
    pub member_state: [u8; MAX_MEMBERS],
    pub member_topics: [[u64; 4]; MAX_MEMBERS],
    pub member_inbox_head: [u32; MAX_MEMBERS],
    pub member_inbox_tail: [u32; MAX_MEMBERS],
    pub member_held_head: [u32; MAX_MEMBERS],
    pub member_held_tail: [u32; MAX_MEMBERS],
    pub topic_live: [u8; MAX_TOPICS],
    pub topic_name: [[u8; TOPIC_BYTES]; MAX_TOPICS],
    pub lock: Mutex,
}

/// Where each region of the segment starts, and how big it is.
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    pub segment_len: usize,
    pub data_start: usize,
    pub stride: [usize; CLASSES],
    pub start: [usize; CLASSES],
    pub blocks: [u32; CLASSES],
}

pub fn geometry() -> &'static Geometry {
    static GEOMETRY: OnceLock<Geometry> = OnceLock::new();
    GEOMETRY.get_or_init(compute)
}

fn compute() -> Geometry {
    let rings = inbox_bytes();
    let data_start = align_up(inbox_base() + 2 * rings, 64);
    let mut stride = [0usize; CLASSES];
    let mut start = [0usize; CLASSES];
    let mut at = data_start;
    for class in 0..CLASSES {
        stride[class] = BLOCK_HDR + CLASS_BYTES[class];
        start[class] = at;
        at += stride[class] * CLASS_BLOCKS[class] as usize;
    }
    Geometry {
        segment_len: at,
        data_start,
        stride,
        start,
        blocks: CLASS_BLOCKS,
    }
}

pub fn header_bytes() -> usize {
    size_of::<Header>()
}

pub fn inbox_base() -> usize {
    align_up(header_bytes(), 64)
}

pub fn inbox_bytes() -> usize {
    MAX_MEMBERS * INBOX_CAP * size_of::<Entry>()
}

pub fn held_base() -> usize {
    inbox_base() + inbox_bytes()
}

/// The base of one member's ring. Members must not share a ring: each owns
/// `INBOX_CAP` entries.
pub fn ring_base(member: usize, held: bool) -> usize {
    let base = if held { held_base() } else { inbox_base() };
    base + member * INBOX_CAP * size_of::<Entry>()
}

/// The offset of a member's ring, `slot` entries in, for `head`/`tail` counters.
pub fn ring_slot(base: usize, counter: u32) -> usize {
    base + (counter as usize % INBOX_CAP) * size_of::<Entry>()
}

/// The class whose payload capacity is the smallest that fits `len`.
pub fn class_for(len: usize) -> Option<usize> {
    CLASS_BYTES.iter().position(|bytes| *bytes >= len)
}

/// `(class, payload offset)` for a frame offset, or `None` when it is not the
/// start of a block's payload.
pub fn block_at(offset: u32) -> Option<(usize, usize)> {
    let ge = geometry();
    let offset = offset as usize;
    for class in 0..CLASSES {
        let start = ge.start[class];
        let span = ge.stride[class] * ge.blocks[class] as usize;
        if offset < start + BLOCK_HDR || offset >= start + span {
            continue;
        }
        if (offset - start) % ge.stride[class] != BLOCK_HDR {
            return None;
        }
        return Some((class, (offset - start) / ge.stride[class]));
    }
    None
}

pub fn block_start(class: usize, index: usize) -> usize {
    geometry().start[class] + index * geometry().stride[class]
}

fn align_up(value: usize, align: usize) -> usize {
    value.div_ceil(align) * align
}
