//! The `rt:fcgi` native module.
//!
//! `op_fcgi_request` is deferred: the host hands over the task id and keeps
//! ticking, while a module-owned thread runs the request on a current-thread
//! Tokio runtime and calls [`HostHandle::complete`] with the JSON reply.

use std::cell::Cell;
use std::path::PathBuf;
use std::time::Duration;

use rt_plugin::abi::{
    Arg, Args, Bytes, HostHandle, HostV1, OpDesc, Out, PluginV1, Ret, ABI_VERSION, KIND_UNIT,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

const BUILD_ID: &str = env!("JREX_BUILD_ID");
const DEFAULT_TIMEOUT_MS: u64 = 60_000;

thread_local! {
    static HOST: Cell<HostHandle> = const { Cell::new(HostHandle::new(std::ptr::null())) };
}

unsafe extern "C" fn init(host: *const HostV1) {
    HOST.with(|cell| cell.set(HostHandle::new(host)));
}

/// The op body. The JSON arrives as one stringified argument; the request runs
/// on its own thread so the runtime's event loop is never blocked.
unsafe extern "C" fn fcgi_request(args: *const Arg, count: usize, task: u64) {
    // SAFETY: the caller supplies `count` valid args.
    let args = unsafe { Args::new(args, count) };
    let host = HOST.with(Cell::get);
    let instance = host.instance();
    let decoded = serde_json::from_str::<FcgiArgs>(args.str(0))
        .map(crate::Request::from)
        .map_err(|error| format!("rt:fcgi: {error}"));
    match decoded {
        Ok(request) => {
            let _ = std::thread::spawn(move || finish(host, instance, task, run(&request)));
        }
        Err(error) => finish(host, instance, task, Err(error)),
    }
}

fn run(request: &crate::Request) -> Result<String, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let response = runtime
        .block_on(crate::request(request))
        .map_err(|error| error.to_string())?;
    serde_json::to_string(&FcgiReply::from(&response)).map_err(|error| error.to_string())
}

fn finish(host: HostHandle, instance: u64, task: u64, result: Result<String, String>) {
    let mut out = Out {
        kind: KIND_UNIT,
        num: 0.0,
        wide: 0,
        bytes: Bytes::EMPTY,
    };
    {
        // SAFETY: the caller supplies a writable `out`.
        let mut out = unsafe { Ret::new(&mut out) };
        match &result {
            Ok(json) => out.json(json),
            Err(error) => out.error(error),
        }
    }
    host.complete(instance, task, &out);
}

/// The JSON argument, with the same field names `rt-core` used for `FcgiArgs`.
#[derive(Deserialize)]
struct FcgiArgs {
    socket: String,
    #[serde(default)]
    params: Vec<(String, String)>,
    #[serde(default, deserialize_with = "stdin_bytes")]
    stdin: Vec<u8>,
    timeout_ms: Option<u64>,
}

impl From<FcgiArgs> for crate::Request {
    fn from(args: FcgiArgs) -> Self {
        Self {
            socket: PathBuf::from(args.socket),
            params: args.params,
            stdin: args.stdin,
            timeout: Duration::from_millis(args.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS)),
        }
    }
}

/// The JSON reply, mirroring `rt-core`'s `FcgiReply` field for field.
#[derive(Serialize)]
struct FcgiReply {
    stdout: ReplyBytes,
    stderr: ReplyBytes,
    app_status: u32,
    protocol_status: u8,
}

impl From<&crate::Response> for FcgiReply {
    fn from(response: &crate::Response) -> Self {
        Self {
            stdout: ReplyBytes(response.stdout.clone()),
            stderr: ReplyBytes(response.stderr.clone()),
            app_status: response.app_status,
            protocol_status: response.protocol_status,
        }
    }
}

/// The same byte wire form as `rt-core`'s `wire::Bytes`: `serialize_bytes`.
struct ReplyBytes(Vec<u8>);

impl Serialize for ReplyBytes {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&self.0)
    }
}

/// Bytes travel as `null`, a string, an array of numbers, an object with a
/// `data` field, or the numeric-key object a `Uint8Array` stringifies to.
fn stdin_bytes<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    decode_bytes(&value).map_err(serde::de::Error::custom)
}

fn decode_bytes(value: &Value) -> Result<Vec<u8>, String> {
    match value {
        Value::Null => Ok(Vec::new()),
        Value::String(text) => Ok(text.as_bytes().to_vec()),
        Value::Array(items) => items.iter().map(decode_byte).collect(),
        Value::Object(fields) => match fields.get("data") {
            Some(data) => decode_bytes(data),
            None => decode_indexed(fields),
        },
        _ => Err("stdin must be bytes, a byte array, a string, or null".to_string()),
    }
}

fn decode_indexed(fields: &serde_json::Map<String, Value>) -> Result<Vec<u8>, String> {
    let mut pairs = fields
        .iter()
        .map(|(key, value)| {
            let index = key
                .parse::<usize>()
                .map_err(|_| format!("stdin has an unknown field `{key}`"))?;
            Ok((index, decode_byte(value)?))
        })
        .collect::<Result<Vec<_>, String>>()?;
    pairs.sort_by_key(|(index, _)| *index);
    Ok(pairs.into_iter().map(|(_, byte)| byte).collect())
}

fn decode_byte(value: &Value) -> Result<u8, String> {
    value
        .as_u64()
        .map(|byte| byte as u8)
        .ok_or_else(|| "stdin byte is not a number".to_string())
}

static OPS: [OpDesc; 1] = [OpDesc::deferred(
    Bytes::from_slice(b"op_fcgi_request"),
    fcgi_request,
)];

/// The exported module table.
#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:fcgi"),
    ops: OPS.as_ptr(),
    op_count: OPS.len(),
    init: Some(init),
    shutdown: None,
};

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use rt_plugin::abi::{ABI_VERSION, KIND_ERROR};

    use super::*;

    static COMPLETED: Mutex<Option<HashMap<u64, (u32, String)>>> = Mutex::new(None);

    unsafe extern "C" fn record(_instance: u64, task: u64, out: *const Out) {
        // SAFETY: the host passes a live `Out` and the module keeps its buffers.
        let Some(out) = (unsafe { out.as_ref() }) else {
            return;
        };
        // SAFETY: the host passes a live `Out` and the module keeps its buffers.
        let text = unsafe { out.bytes.as_str() }.to_string();
        if let Ok(mut slot) = COMPLETED.lock() {
            slot.get_or_insert_with(HashMap::new)
                .insert(task, (out.kind, text));
        }
    }

    fn wait(task: u64) -> (u32, String) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(slot) = COMPLETED.lock() {
                if let Some(done) = slot.as_ref().and_then(|done| done.get(&task)) {
                    return done.clone();
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("completion for task {task} never arrived");
    }

    fn call(host: &HostV1, payload: &str, task: u64) {
        // SAFETY: `host` outlives the module and every op it runs.
        unsafe { init(host) };
        let args = [Arg {
            kind: rt_plugin::KIND_STR,
            num: 0.0,
            wide: 0,
            bytes: Bytes::from_slice(payload.as_bytes()),
        }];
        // SAFETY: the test calls the op with live args and a valid host.
        unsafe { fcgi_request(args.as_ptr(), args.len(), task) };
    }

    #[test]
    fn an_unreachable_socket_completes_with_an_error() {
        let host = HostV1 {
            abi: ABI_VERSION,
            log: None,
            complete: Some(record),
            instance: None,
            set_bus_member: None,
        };
        call(
            &host,
            r#"{"socket":"/nonexistent/jsrex-fcgi.sock","params":[],"stdin":null,"timeout_ms":250}"#,
            7,
        );
        let (kind, message) = wait(7);
        assert_eq!(kind, KIND_ERROR);
        assert!(!message.is_empty());
    }

    #[test]
    fn malformed_json_completes_with_an_error() {
        let host = HostV1 {
            abi: ABI_VERSION,
            log: None,
            complete: Some(record),
            instance: None,
            set_bus_member: None,
        };
        call(&host, "not json", 8);
        let (kind, message) = wait(8);
        assert_eq!(kind, KIND_ERROR);
        assert!(message.starts_with("rt:fcgi:"));
    }

    #[test]
    fn the_reply_carries_bytes_as_serialized_bytes() {
        let response = crate::Response {
            stdout: b"ok".to_vec(),
            stderr: Vec::new(),
            app_status: 3,
            protocol_status: 0,
        };
        let value = serde_json::to_value(FcgiReply::from(&response)).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "stdout": [111, 107],
                "stderr": [],
                "app_status": 3,
                "protocol_status": 0
            })
        );
    }

    #[test]
    fn stdin_accepts_the_byte_wire_forms() {
        assert_eq!(decode_bytes(&Value::Null).unwrap(), Vec::<u8>::new());
        assert_eq!(
            decode_bytes(&serde_json::json!([1, 2])).unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            decode_bytes(&serde_json::json!({ "data": [3, 4] })).unwrap(),
            vec![3, 4]
        );
        assert_eq!(
            decode_bytes(&serde_json::json!({ "1": 6, "0": 5 })).unwrap(),
            vec![5, 6]
        );
    }
}
