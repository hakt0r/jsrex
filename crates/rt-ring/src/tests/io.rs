use std::ffi::CString;
use std::io::Read;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use super::support::{load_file_into_arena, run, temp_path, wait_one};
use crate::{BufRef, FdRef, Op, Reactor, EXTERNAL_BASE, STATX_BUF_LEN};

#[test]
fn submit_read_into_places_bytes_in_arena() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let arena = r.register_arena(4096, 8).expect("register arena");

        let path = temp_path("read");
        let contents = b"jsrex zero-copy read\n";
        std::fs::write(&path, contents).expect("write file");
        let cpath = CString::new(path.as_os_str().as_encoded_bytes()).expect("cstring");
        let open = r
            .submit(Op::OpenAt {
                dirfd: libc::AT_FDCWD,
                path: cpath,
                flags: libc::O_RDONLY,
                mode: 0,
            })
            .expect("openat");
        let open = wait_one(&r, open).await;
        assert!(open.result >= 0);

        // Slot 2, so we prove the offset is right.
        let slot = 2u32;
        let id = r
            .submit_read_into(
                FdRef::raw(open.result),
                arena,
                slot,
                contents.len() as u32,
                0,
            )
            .expect("read_into");
        let c = wait_one(&r, id).await;
        assert_eq!(c.result, contents.len() as i32);
        let refs = r.take_refs(id);
        assert_eq!(refs.len(), 1);
        let buf = refs[0];
        assert_eq!(buf.offset, slot * 4096);
        assert_eq!(buf.len, contents.len() as u32);
        assert_eq!(
            &r.arena(buf.arena)[buf.offset as usize..(buf.offset + buf.len) as usize],
            contents
        );
        r.release(buf);

        let _ = std::fs::remove_file(&path);
    });
}

#[test]
fn write_from_arena_writes_expected_bytes() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let arena = r.register_arena(4096, 8).expect("register arena");
        let contents = b"write-from-arena payload";
        let buf = load_file_into_arena(&r, arena, contents).await;

        let dst = temp_path("dst");
        let cdst = CString::new(dst.as_os_str().as_encoded_bytes()).expect("cstring");
        let open = r
            .submit(Op::OpenAt {
                dirfd: libc::AT_FDCWD,
                path: cdst,
                flags: libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
                mode: 0o600,
            })
            .expect("openat dst");
        let open = wait_one(&r, open).await;
        assert!(open.result >= 0);

        let id = r
            .submit(Op::Write {
                fd: FdRef::raw(open.result),
                buf,
                offset: 0,
            })
            .expect("write");
        let c = wait_one(&r, id).await;
        assert_eq!(c.result, contents.len() as i32, "write from arena failed");
        assert_eq!(std::fs::read(&dst).expect("read dst"), contents);

        r.release(buf);
        let _ = std::fs::remove_file(&dst);
    });
}

#[test]
fn send_from_arena_writes_expected_bytes() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let arena = r.register_arena(4096, 8).expect("register arena");
        let contents = b"send-from-arena payload";
        let buf = load_file_into_arena(&r, arena, contents).await;

        let (a, mut b) = UnixStream::pair().expect("socketpair");
        let id = r
            .submit(Op::Send {
                fd: FdRef::raw(a.as_raw_fd()),
                buf,
            })
            .expect("send");
        let c = wait_one(&r, id).await;
        assert_eq!(c.result, contents.len() as i32, "send from arena failed");

        let mut got = vec![0u8; contents.len()];
        std::io::Read::read_exact(&mut b, &mut got).expect("read back");
        assert_eq!(got, contents);

        r.release(buf);
    });
}

#[test]
fn fixed_files_drive_recv_and_send() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let arena = r.register_arena(4096, 8).expect("register arena");
        let (a, b) = UnixStream::pair().expect("socketpair");
        r.register_files(&[a.as_raw_fd(), b.as_raw_fd()])
            .expect("register files");

        // recv on fixed slot 1.
        let recv_id = r
            .submit(Op::Recv {
                fd: FdRef::fixed(1),
            })
            .expect("recv");
        let contents = b"fixed-file send";
        let src = load_file_into_arena(&r, arena, contents).await;

        // send on fixed slot 0, from the arena.
        let send_id = r
            .submit(Op::Send {
                fd: FdRef::fixed(0),
                buf: src,
            })
            .expect("send");
        let s = wait_one(&r, send_id).await;
        assert_eq!(s.result, contents.len() as i32);

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut got = Vec::new();
        while got.is_empty() && Instant::now() < deadline {
            r.drain(&mut Vec::new());
            got = r.take_refs(recv_id);
            if got.is_empty() {
                r.wait(Duration::from_millis(200)).await.unwrap();
            }
        }
        assert_eq!(got.len(), 1);
        let buf = got[0];
        assert_eq!(
            &r.arena(buf.arena)[buf.offset as usize..(buf.offset + buf.len) as usize],
            contents
        );
        r.release(buf);
        r.release(src);
        r.unregister_files().expect("unregister files");
        drop(a);
        drop(b);
    });
}

#[test]
fn statx_result_lands_in_arena() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let path = temp_path("statx");
        std::fs::write(&path, b"x").expect("write");
        let cpath = CString::new(path.as_os_str().as_encoded_bytes()).expect("cstring");
        let id = r
            .submit(Op::Statx {
                dirfd: libc::AT_FDCWD,
                path: cpath,
                flags: 0,
                mask: libc::STATX_BASIC_STATS,
            })
            .expect("statx");
        let c = wait_one(&r, id).await;
        assert_eq!(c.result, 0);
        let refs = r.take_refs(id);
        assert_eq!(refs.len(), 1);
        let buf = refs[0];
        assert_eq!(buf.len, STATX_BUF_LEN as u32);
        assert_eq!(
            &r.arena(buf.arena)[buf.offset as usize..(buf.offset + buf.len) as usize].len(),
            &STATX_BUF_LEN
        );
        r.release(buf);
        let _ = std::fs::remove_file(&path);
    });
}

/// `Op::Splice` moves bytes between descriptors in the kernel — the
/// zero-copy building block. `splice(2)` requires a pipe on one end, so
/// file serving is file→pipe→socket (no user-space copy at any hop).
#[test]
fn splice_moves_a_file_to_a_socket_without_a_copy() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let path = temp_path("splice");
        let contents = b"jsrex zero-copy file body\n";
        std::fs::write(&path, contents).expect("write file");
        let cpath = CString::new(path.as_os_str().as_encoded_bytes()).expect("cstring");
        let open = r
            .submit(Op::OpenAt {
                dirfd: libc::AT_FDCWD,
                path: cpath,
                flags: libc::O_RDONLY,
                mode: 0,
            })
            .expect("openat");
        let open = wait_one(&r, open).await;
        assert!(open.result >= 0);
        let file_fd = open.result;

        let mut pipe = [0i32; 2];
        assert!(unsafe { libc::pipe2(pipe.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } >= 0);
        let (pipe_r, pipe_w) = (pipe[0], pipe[1]);

        let (mut a, b) = UnixStream::pair().expect("socketpair");
        // file -> pipe
        let s1 = r
            .submit(Op::Splice {
                src: FdRef::raw(file_fd),
                src_off: 0,
                dst: FdRef::raw(pipe_w),
                len: contents.len() as u32,
                flags: libc::SPLICE_F_MOVE as u32,
            })
            .expect("splice file->pipe");
        let s1 = wait_one(&r, s1).await;
        assert_eq!(s1.result as usize, contents.len(), "file -> pipe");
        // pipe -> socket
        let s2 = r
            .submit(Op::Splice {
                src: FdRef::raw(pipe_r),
                src_off: -1,
                dst: FdRef::raw(b.as_raw_fd()),
                len: contents.len() as u32,
                flags: libc::SPLICE_F_MOVE as u32,
            })
            .expect("splice pipe->socket");
        let s2 = wait_one(&r, s2).await;
        assert_eq!(s2.result as usize, contents.len(), "pipe -> socket");

        let mut out = vec![0u8; contents.len()];
        a.read_exact(&mut out).expect("read spliced bytes");
        assert_eq!(out, contents);
        unsafe {
            libc::close(file_fd);
            libc::close(pipe_r);
            libc::close(pipe_w);
        }
        let _ = std::fs::remove_file(&path);
    });
}

/// A `BufRef` into an **external** arena (caller-owned memory) is sent in
/// place — no copy into any reactor-owned arena.
#[test]
fn send_reads_directly_from_external_memory() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let data = b"external-memory-body".to_vec();
        let arena = r.register_external(data.as_ptr(), data.len());
        assert!(arena >= EXTERNAL_BASE);

        let (mut a, b) = UnixStream::pair().expect("socketpair");
        let send = r
            .submit(Op::Send {
                fd: FdRef::raw(b.as_raw_fd()),
                buf: BufRef {
                    arena,
                    offset: 0,
                    len: data.len() as u32,
                },
            })
            .expect("send");
        let s = wait_one(&r, send).await;
        assert_eq!(s.result as usize, data.len());

        let mut out = vec![0u8; data.len()];
        a.read_exact(&mut out).expect("read sent bytes");
        assert_eq!(out, data);
        r.unregister_external(arena);
        // The buffer is still alive; the reactor never owned it.
        assert_eq!(data, b"external-memory-body");
    });
}
