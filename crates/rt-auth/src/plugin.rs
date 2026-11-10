//! The `rt:auth` native module.
//!
//! The op bodies are the same `rt-auth` calls `rt-core` used to wrap; the only
//! difference is the boundary: tagged [`Arg`]s in, a JSON result or an error
//! string out. The JS surface and the four `op_auth_*` names are unchanged, so
//! an installation without this module fails in `core.op` exactly like any
//! unknown op.
//!
//! Every op is deferred and settles on the module's own worker thread. One
//! long-lived thread, not one per call, because `rt-auth` keeps its live-session
//! table in a thread-local: `op_auth_session_open` and `op_auth_session_close`
//! must run on the same thread for a handle to be found.

use std::cell::Cell;
use std::sync::mpsc::{self, Sender};
use std::sync::OnceLock;

use serde::Serialize;

use rt_plugin::abi::{
    Arg, Args, Bytes, HostHandle, HostV1, OpDesc, Out, PluginV1, Ret, ABI_VERSION, KIND_UNIT,
};

const BUILD_ID: &str = env!("JREX_BUILD_ID");

type Job = Box<dyn FnOnce() + Send + 'static>;

static QUEUE: OnceLock<Sender<Job>> = OnceLock::new();

thread_local! {
    static HOST: Cell<HostHandle> = const { Cell::new(HostHandle::new(std::ptr::null())) };
}

unsafe extern "C" fn init(host: *const HostV1) {
    HOST.with(|cell| cell.set(HostHandle::new(host)));
}

unsafe extern "C" fn auth_probe(_args: *const Arg, _count: usize, task: u64) {
    let host = HOST.with(Cell::get);
    let instance = host.instance();
    submit(move || host.complete(instance, task, &boolean_out(crate::probe())));
}

unsafe extern "C" fn auth_verify(args: *const Arg, count: usize, task: u64) {
    // SAFETY: the caller supplies `count` valid args.
    let args = unsafe { Args::new(args, count) };
    let service = args.str(0).to_string();
    let user = args.str(1).to_string();
    let password = args.str(2).to_string();
    let host = HOST.with(Cell::get);
    let instance = host.instance();
    submit(move || {
        let secret = crate::Secret::new(&password);
        let reply = crate::verify(&service, &user, &secret).map(auth_reply);
        host.complete(instance, task, &reply_out(reply));
    });
}

unsafe extern "C" fn auth_session_open(args: *const Arg, count: usize, task: u64) {
    // SAFETY: the caller supplies `count` valid args.
    let args = unsafe { Args::new(args, count) };
    let service = args.str(0).to_string();
    let user = args.str(1).to_string();
    let tty = args.str(2).to_string();
    let display = args.str(3).to_string();
    let host = HOST.with(Cell::get);
    let instance = host.instance();
    submit(move || {
        let spec = crate::SessionSpec {
            service: &service,
            user: &user,
            tty: non_empty(&tty),
            display: non_empty(&display),
        };
        let reply = crate::open_session(&spec).map(session_reply);
        host.complete(instance, task, &reply_out(reply));
    });
}

unsafe extern "C" fn auth_session_close(args: *const Arg, count: usize, task: u64) {
    // SAFETY: the caller supplies `count` valid args.
    let args = unsafe { Args::new(args, count) };
    let id = args.u32(0);
    let host = HOST.with(Cell::get);
    let instance = host.instance();
    submit(move || {
        let reply = crate::close_session(id).map(auth_reply);
        host.complete(instance, task, &reply_out(reply));
    });
}

fn submit(job: impl FnOnce() + Send + 'static) {
    if let Err(mpsc::SendError(job)) = queue().send(Box::new(job)) {
        std::thread::spawn(job);
    }
}

fn queue() -> &'static Sender<Job> {
    QUEUE.get_or_init(|| {
        let (send, jobs) = mpsc::channel::<Job>();
        std::thread::spawn(move || {
            for job in jobs {
                job();
            }
        });
        send
    })
}

fn non_empty(value: &str) -> Option<&str> {
    (!value.is_empty()).then_some(value)
}

fn auth_reply(outcome: crate::Outcome) -> AuthReply {
    AuthReply {
        ok: outcome.ok,
        code: outcome.code,
        name: outcome.name,
        message: outcome.message,
    }
}

fn session_reply(opened: crate::Opened) -> SessionReply {
    SessionReply {
        ok: opened.ok,
        id: opened.id,
        code: opened.code,
        name: opened.name,
        message: opened.message,
        env: opened.env,
    }
}

fn boolean_out(value: bool) -> Out {
    let mut out = empty_out();
    // SAFETY: `out` is a live local Out for this write.
    unsafe { Ret::new(&mut out) }.boolean(value);
    out
}

fn reply_out<T: Serialize>(result: Result<T, crate::Error>) -> Out {
    let mut out = empty_out();
    match result {
        Ok(value) => write_json(&mut out, &value),
        Err(error) => write_error(&mut out, &error.to_string()),
    }
    out
}

fn write_json<T: Serialize>(out: &mut Out, value: &T) {
    match serde_json::to_string(value) {
        // SAFETY: `out` is a live local Out for this write.
        Ok(text) => unsafe { Ret::new(out) }.json(&text),
        Err(error) => write_error(out, &error.to_string()),
    }
}

fn write_error(out: &mut Out, message: &str) {
    // SAFETY: `out` is a live local Out for this write.
    unsafe { Ret::new(out) }.error(message);
}

fn empty_out() -> Out {
    Out {
        kind: KIND_UNIT,
        num: 0.0,
        wide: 0,
        bytes: Bytes::EMPTY,
    }
}

static OPS: [OpDesc; 4] = [
    OpDesc::deferred(Bytes::from_slice(b"op_auth_probe"), auth_probe),
    OpDesc::deferred(Bytes::from_slice(b"op_auth_verify"), auth_verify),
    OpDesc::deferred(
        Bytes::from_slice(b"op_auth_session_open"),
        auth_session_open,
    ),
    OpDesc::deferred(
        Bytes::from_slice(b"op_auth_session_close"),
        auth_session_close,
    ),
];

/// The exported module table.
#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:auth"),
    ops: OPS.as_ptr(),
    op_count: OPS.len(),
    init: Some(init),
    shutdown: None,
};

#[derive(Serialize)]
struct AuthReply {
    ok: bool,
    code: i32,
    name: &'static str,
    message: String,
}

#[derive(Serialize)]
struct SessionReply {
    ok: bool,
    id: u32,
    code: i32,
    name: &'static str,
    message: String,
    env: Vec<(String, String)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    use rt_plugin::abi::{KIND_BOOL, KIND_ERROR, KIND_U32};

    #[derive(Clone, Debug)]
    struct Record {
        task: u64,
        kind: u32,
        num: f64,
        bytes: Vec<u8>,
    }

    static RECORDS: std::sync::Mutex<Vec<Record>> = std::sync::Mutex::new(Vec::new());

    unsafe extern "C" fn capture(_instance: u64, task: u64, out: *const Out) {
        // SAFETY: the host passes a live `Out` and the module keeps its buffers.
        let out = unsafe { *out };
        // SAFETY: the host passes a live `Out` and the module keeps its buffers.
        let bytes = unsafe { out.bytes.as_slice() }.to_vec();
        RECORDS.lock().unwrap().push(Record {
            task,
            kind: out.kind,
            num: out.num,
            bytes,
        });
    }

    static HOST_TABLE: HostV1 = HostV1 {
        abi: ABI_VERSION,
        log: None,
        complete: Some(capture),
        instance: None,
        set_bus_member: None,
    };

    fn record(task: u64) -> Record {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let found = RECORDS
                .lock()
                .unwrap()
                .iter()
                .find(|record| record.task == task)
                .cloned();
            if let Some(record) = found {
                return record;
            }
            assert!(Instant::now() < deadline, "task {task} never completed");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn probe_completes_with_a_boolean() {
        // SAFETY: `HOST_TABLE` is a static that outlives the module.
        unsafe { init(&HOST_TABLE) };
        // SAFETY: the test calls the op with a live host and task id.
        unsafe { auth_probe(std::ptr::null(), 0, 101) };
        let out = record(101);
        assert_eq!(out.kind, KIND_BOOL);
        assert!(out.num == 0.0 || out.num == 1.0);
    }

    #[test]
    fn an_unknown_session_completes_with_an_error() {
        // SAFETY: `HOST_TABLE` is a static that outlives the module.
        unsafe { init(&HOST_TABLE) };
        let args = [Arg {
            kind: KIND_U32,
            num: 7.0,
            wide: 0,
            bytes: Bytes::EMPTY,
        }];
        // SAFETY: the test calls the op with live args and a task id.
        unsafe { auth_session_close(args.as_ptr(), args.len(), 202) };
        let out = record(202);
        assert_eq!(out.kind, KIND_ERROR);
        assert_eq!(
            String::from_utf8_lossy(&out.bytes),
            "unknown or closed auth session 7"
        );
    }
}
