//! The shared-memory segment: one POSIX shared-memory object, mapped read-write
//! by every process that joins the bus.
//!
//! The first process to create it initializes the header and publishes `MAGIC`
//! last; a peer that lost the creation race spins until the header is complete.
//! The mutex inside the header is process-shared **and robust**, so a process
//! that dies mid-operation does not wedge the bus: the next locker gets
//! `EOWNERDEAD` and repairs the allocator (`crate::alloc::rebuild`).

use std::ffi::CString;
use std::io;
use std::os::unix::io::FromRawFd;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use crate::layout::{self, Geometry, Header, MAGIC, VERSION};

const PTHREAD_PROCESS_SHARED: libc::c_int = 1;
const PTHREAD_MUTEX_ROBUST: libc::c_int = 1;

extern "C" {
    fn pthread_mutexattr_init(attr: *mut libc::c_void) -> libc::c_int;
    fn pthread_mutexattr_destroy(attr: *mut libc::c_void) -> libc::c_int;
    fn pthread_mutexattr_setpshared(attr: *mut libc::c_void, value: libc::c_int) -> libc::c_int;
    fn pthread_mutexattr_setrobust(attr: *mut libc::c_void, value: libc::c_int) -> libc::c_int;
    fn pthread_mutex_init(mutex: *mut libc::c_void, attr: *const libc::c_void) -> libc::c_int;
    fn pthread_mutex_lock(mutex: *mut libc::c_void) -> libc::c_int;
    fn pthread_mutex_unlock(mutex: *mut libc::c_void) -> libc::c_int;
    fn pthread_mutex_consistent(mutex: *mut libc::c_void) -> libc::c_int;
}

#[repr(C, align(8))]
struct MutexAttr {
    bytes: [u8; 8],
}

/// A mapped bus segment. The handle is immutable; everything mutable lives in
/// the mapping and is reached through raw pointers under [`Segment::lock`].
pub struct Segment {
    base: NonNull<u8>,
    len: usize,
    name: String,
}

// SAFETY: the mapping is process-wide memory, and every mutable access goes
// through the process-shared mutex in its header. The handle owns no per-thread
// state, so any thread may hold it.
unsafe impl Send for Segment {}
unsafe impl Sync for Segment {}

impl Segment {
    /// Join the segment called `name`, creating and initializing it when this is
    /// the first process to ask.
    pub fn open(name: &str) -> io::Result<Self> {
        let geometry = layout::geometry();
        let path = shm_name(name);
        let (fd, created) = open_shm(&path, geometry.segment_len)?;
        let base = mmap_fd(fd, geometry.segment_len)?;
        // SAFETY: `fd` was only needed to establish the mapping.
        drop(unsafe { std::os::unix::io::OwnedFd::from_raw_fd(fd) });
        let segment = Self {
            base,
            len: geometry.segment_len,
            name: name.to_string(),
        };
        if created {
            segment.init_header(geometry)?;
        } else {
            segment.await_header(&path)?;
        }
        Ok(segment)
    }

    pub fn base(&self) -> *mut u8 {
        self.base.as_ptr()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Take the segment's one lock. A `repaired` guard means the previous holder
    /// died mid-operation; the caller must rebuild before trusting the
    /// allocator.
    pub fn lock(&self) -> io::Result<Guard<'_>> {
        let mutex = self.mutex_ptr();
        // SAFETY: `mutex` points at the header's process-shared, robust mutex,
        // which is valid for the life of the mapping.
        let rc = unsafe { pthread_mutex_lock(mutex) };
        if rc == 0 {
            return Ok(Guard {
                segment: self,
                repaired: false,
            });
        }
        if rc == libc::EOWNERDEAD {
            // SAFETY: we hold the lock now; making it consistent tells glibc the
            // state has been repaired (the caller rebuilds the allocator).
            unsafe { pthread_mutex_consistent(mutex) };
            return Ok(Guard {
                segment: self,
                repaired: true,
            });
        }
        Err(io::Error::from_raw_os_error(rc))
    }

    pub(crate) fn header(&self) -> *mut Header {
        self.base.as_ptr().cast()
    }

    /// A typed pointer to `offset` inside the mapping. Offsets come from the
    /// validated layout, so they are 16-byte aligned like the blocks and rings.
    pub(crate) fn at<T>(&self, offset: usize) -> *mut T {
        // SAFETY: `offset` is a layout offset below `segment_len`; the mapping is
        // at least that long.
        unsafe { self.base.as_ptr().add(offset).cast() }
    }

    pub(crate) fn mutex_ptr(&self) -> *mut libc::c_void {
        let header = self.header();
        // SAFETY: `Header` is `repr(C)` and `lock` is a field of it; the pointer
        // derives from the mapping's base.
        unsafe { std::ptr::addr_of_mut!((*header).lock) as *mut libc::c_void }
    }

    fn init_header(&self, geometry: &Geometry) -> io::Result<()> {
        let header = self.header();
        // SAFETY: the object was created by us and is private until MAGIC is
        // published, so no peer reads it yet.
        unsafe {
            for class in 0..layout::CLASSES {
                (*header).class_stride[class] = geometry.stride[class] as u32;
                (*header).class_start[class] = geometry.start[class] as u32;
                (*header).class_free[class] = 0;
                let blocks = geometry.blocks[class];
                for index in 0..blocks {
                    let at = geometry.start[class] + index as usize * geometry.stride[class];
                    let block = self.at::<layout::Block>(at);
                    (*block).next = if index + 1 < blocks {
                        index + 1
                    } else {
                        layout::NONE
                    };
                    (*block).refs = 0;
                    (*block).len = 0;
                    (*block).class = class as u16;
                    (*block).state = layout::FREE;
                }
            }
            for member in 0..layout::MAX_MEMBERS {
                (*header).member_pid[member] = 0;
                (*header).member_state[member] = 0;
                (*header).member_inbox_head[member] = 0;
                (*header).member_inbox_tail[member] = 0;
                (*header).member_held_head[member] = 0;
                (*header).member_held_tail[member] = 0;
            }
            (*header).segment_len = geometry.segment_len as u32;
            (*header).data_start = geometry.data_start as u32;
            (*header).published = 0;
            (*header).dropped = 0;
            (*header).version = VERSION;
        }
        init_mutex(self.mutex_ptr())?;
        // Publish the magic last: a peer spinning on it must never observe a
        // half-initialized header.
        unsafe { std::ptr::write_volatile(std::ptr::addr_of_mut!((*header).magic), MAGIC) };
        Ok(())
    }

    fn await_header(&self, path: &str) -> io::Result<()> {
        let header = self.header();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            // SAFETY: the mapping holds a full header; MAGIC is written last.
            let magic = unsafe { std::ptr::read_volatile(std::ptr::addr_of!((*header).magic)) };
            let version = unsafe { std::ptr::read_volatile(std::ptr::addr_of!((*header).version)) };
            let segment_len =
                unsafe { std::ptr::read_volatile(std::ptr::addr_of!((*header).segment_len)) };
            if magic == MAGIC && version == VERSION {
                if segment_len as usize != self.len {
                    return Err(invalid("rt:bus: segment was created with a different size"));
                }
                return Ok(());
            }
            if Instant::now() > deadline {
                return Err(invalid(&format!(
                    "rt:bus: {path} never finished initializing"
                )));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// Unlink the segment called `name`. Mappings stay valid until they close, so a
/// process that already opened this bus keeps using its mapping; only a fresh
/// [`Segment::open`] in a process without one creates a new object under the
/// name.
///
/// This is how a caller discards a bus: unlink it right after opening to make
/// the object anonymous (it disappears when the last mapping closes, even after
/// a crash), or unlink a stale name before creating the bus afresh.
pub fn remove(name: &str) -> io::Result<()> {
    let path = shm_name(name);
    let cpath = CString::new(path).map_err(|_| invalid("rt:bus: bad bus name"))?;
    // SAFETY: `cpath` is a valid NUL-terminated name; unlinking it touches no
    // mapping and releases nothing this process still uses.
    let rc = unsafe { libc::shm_unlink(cpath.as_ptr()) };
    if rc == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ENOENT) => Ok(()),
        _ => Err(error),
    }
}

/// Unlocks on drop.
pub struct Guard<'a> {
    segment: &'a Segment,
    repaired: bool,
}

impl Guard<'_> {
    /// Whether the previous holder died mid-operation (a rebuild is required).
    pub fn repaired(&self) -> bool {
        self.repaired
    }
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        // SAFETY: we hold the lock this guard took.
        unsafe { pthread_mutex_unlock(self.segment.mutex_ptr()) };
    }
}

fn init_mutex(mutex: *mut libc::c_void) -> io::Result<()> {
    let mut attr = MutexAttr { bytes: [0; 8] };
    // SAFETY: `attr` is an aligned, zeroed attribute region and `mutex` is the
    // header slot this process owns; the attribute is destroyed before return.
    unsafe {
        if pthread_mutexattr_init(attr.bytes.as_mut_ptr().cast()) != 0 {
            return Err(invalid("rt:bus: mutex attribute init failed"));
        }
        let attr_ptr = attr.bytes.as_mut_ptr().cast();
        pthread_mutexattr_setpshared(attr_ptr, PTHREAD_PROCESS_SHARED);
        pthread_mutexattr_setrobust(attr_ptr, PTHREAD_MUTEX_ROBUST);
        let rc = pthread_mutex_init(mutex, attr.bytes.as_ptr().cast());
        pthread_mutexattr_destroy(attr_ptr);
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc));
        }
    }
    Ok(())
}

fn shm_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    // SAFETY: `geteuid` is a pure syscall wrapper.
    format!("/jsrex-bus-{}-{}", unsafe { libc::geteuid() }, safe)
}

/// Open (creating when needed) the shared-memory object, returning its fd and
/// whether this process created it.
fn open_shm(path: &str, len: usize) -> io::Result<(libc::c_int, bool)> {
    let cpath = CString::new(path).map_err(|_| invalid("rt:bus: bad bus name"))?;
    // SAFETY: `cpath` is a valid NUL-terminated string; the flags are a plain
    // open(2)-style bitmask.
    let fd = unsafe {
        libc::shm_open(
            cpath.as_ptr(),
            libc::O_CREAT | libc::O_EXCL | libc::O_RDWR | libc::O_CLOEXEC,
            0o600,
        )
    };
    if fd >= 0 {
        // SAFETY: we created `fd` and own it until it is handed to the mapping.
        unsafe {
            if libc::ftruncate(fd, len as libc::off_t) != 0 {
                return Err(io::Error::last_os_error());
            }
            libc::fchmod(fd, 0o600);
        }
        return Ok((fd, true));
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(libc::EEXIST) {
        return Err(error);
    }
    // SAFETY: `cpath` is valid; the existing object is opened read-write.
    let fd = unsafe { libc::shm_open(cpath.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC, 0o600) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((fd, false))
}

fn mmap_fd(fd: libc::c_int, len: usize) -> io::Result<NonNull<u8>> {
    // SAFETY: `fd` is an open shared-memory object of at least `len` bytes.
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd,
            0,
        )
    };
    if ptr == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    NonNull::new(ptr.cast()).ok_or_else(|| io::Error::other("rt:bus: mmap returned null"))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
