//! The `rt:systemd` native module.
//!
//! The op bodies are the same `rt-systemd` calls `rt-core` used to wrap; the
//! only difference is the boundary: tagged [`Arg`]s in, a JSON result or an
//! error string out. The JS surface and every `op_systemd_*` name are unchanged,
//! so an installation without this module fails in `core.op` exactly like any
//! unknown op.

use std::io;

use rt_os::dbus::Value as DbusValue;
use rt_plugin::abi::{Arg, Args, Bytes, OpDesc, Out, PluginV1, Ret, ABI_VERSION};

const BUILD_ID: &str = env!("JREX_BUILD_ID");

unsafe extern "C" fn probe(_args: *const Arg, _count: usize, out: *mut Out) {
    let mut out = unsafe { Ret::new(out) };
    out.boolean(crate::probe());
}

unsafe extern "C" fn notify(args: *const Arg, count: usize, out: *mut Out) {
    let args = unsafe { Args::new(args, count) };
    let mut out = unsafe { Ret::new(out) };
    reply(&mut out, crate::notify(args.str(0)), |out, ()| out.unit());
}

unsafe extern "C" fn status(_args: *const Arg, _count: usize, out: *mut Out) {
    let mut out = unsafe { Ret::new(out) };
    match crate::status() {
        Ok(status) => json(&mut out, status_json(status)),
        Err(error) => fail(&mut out, error),
    }
}

unsafe extern "C" fn unit_start(args: *const Arg, count: usize, out: *mut Out) {
    let args = unsafe { Args::new(args, count) };
    let mut out = unsafe { Ret::new(out) };
    reply(
        &mut out,
        crate::start_unit(args.str(0), args.str(1)),
        |out, path| out.string(&path),
    );
}

unsafe extern "C" fn unit_stop(args: *const Arg, count: usize, out: *mut Out) {
    let args = unsafe { Args::new(args, count) };
    let mut out = unsafe { Ret::new(out) };
    reply(
        &mut out,
        crate::stop_unit(args.str(0), args.str(1)),
        |out, path| out.string(&path),
    );
}

unsafe extern "C" fn unit_restart(args: *const Arg, count: usize, out: *mut Out) {
    let args = unsafe { Args::new(args, count) };
    let mut out = unsafe { Ret::new(out) };
    reply(
        &mut out,
        crate::restart_unit(args.str(0), args.str(1)),
        |out, path| out.string(&path),
    );
}

unsafe extern "C" fn units(_args: *const Arg, _count: usize, out: *mut Out) {
    let mut out = unsafe { Ret::new(out) };
    match crate::units() {
        Ok(units) => json(&mut out, units_json(units)),
        Err(error) => fail(&mut out, error),
    }
}

unsafe extern "C" fn unit_property(args: *const Arg, count: usize, out: *mut Out) {
    let args = unsafe { Args::new(args, count) };
    let mut out = unsafe { Ret::new(out) };
    match crate::unit_property(args.str(0), args.str(1)) {
        Ok(Some(value)) => json(&mut out, property_json(value)),
        Ok(None) => out.json("null"),
        Err(error) => fail(&mut out, error),
    }
}

unsafe extern "C" fn sessions(_args: *const Arg, _count: usize, out: *mut Out) {
    let mut out = unsafe { Ret::new(out) };
    match crate::sessions() {
        Ok(sessions) => json(&mut out, sessions_json(sessions)),
        Err(error) => fail(&mut out, error),
    }
}

unsafe extern "C" fn can(args: *const Arg, count: usize, out: *mut Out) {
    let args = unsafe { Args::new(args, count) };
    let mut out = unsafe { Ret::new(out) };
    match power_action(args.str(0)) {
        Ok(action) => reply(&mut out, crate::can(action), |out, answer| {
            out.string(&answer)
        }),
        Err(error) => fail(&mut out, error),
    }
}

unsafe extern "C" fn power(args: *const Arg, count: usize, out: *mut Out) {
    let args = unsafe { Args::new(args, count) };
    let mut out = unsafe { Ret::new(out) };
    match power_action(args.str(0)) {
        Ok(action) => reply(&mut out, crate::power(action, args.bool(1)), |out, ()| {
            out.unit()
        }),
        Err(error) => fail(&mut out, error),
    }
}

fn reply<T>(out: &mut Ret, result: io::Result<T>, ok: fn(&mut Ret, T)) {
    match result {
        Ok(value) => ok(out, value),
        Err(error) => fail(out, error),
    }
}

fn fail(out: &mut Ret, error: io::Error) {
    out.error(&format!("rt:systemd: {error}"));
}

fn json(out: &mut Ret, value: serde_json::Value) {
    match serde_json::to_string(&value) {
        Ok(text) => out.json(&text),
        Err(error) => fail(out, io::Error::other(error)),
    }
}

fn status_json(status: crate::Status) -> serde_json::Value {
    serde_json::json!({
        "state": status.state,
        "jobs": status.jobs.into_iter().map(job_json).collect::<Vec<_>>(),
    })
}

fn job_json(job: crate::Job) -> serde_json::Value {
    serde_json::json!({
        "id": job.id,
        "unit": job.unit,
        "kind": job.kind,
        "state": job.state,
        "job": job.job,
        "unit_path": job.unit_path,
    })
}

fn units_json(units: Vec<crate::Unit>) -> serde_json::Value {
    serde_json::json!({ "units": units.into_iter().map(unit_json).collect::<Vec<_>>() })
}

fn unit_json(unit: crate::Unit) -> serde_json::Value {
    serde_json::json!({
        "name": unit.name,
        "description": unit.description,
        "load": unit.load,
        "active": unit.active,
        "sub": unit.sub,
        "following": unit.following,
        "object": unit.object,
    })
}

fn sessions_json(sessions: Vec<crate::Session>) -> serde_json::Value {
    serde_json::json!({ "sessions": sessions.into_iter().map(session_json).collect::<Vec<_>>() })
}

fn session_json(session: crate::Session) -> serde_json::Value {
    serde_json::json!({
        "id": session.id,
        "uid": session.uid,
        "user": session.user,
        "seat": session.seat,
        "path": session.path,
    })
}

fn property_json(value: DbusValue) -> serde_json::Value {
    match value {
        DbusValue::Variant(inner) => property_json(*inner),
        DbusValue::Bool(flag) => serde_json::Value::Bool(flag),
        DbusValue::Byte(number) => number.into(),
        DbusValue::U32(number) => number.into(),
        DbusValue::U64(number) => number.into(),
        DbusValue::I32(number) => number.into(),
        DbusValue::I64(number) => number.into(),
        DbusValue::Str(text) | DbusValue::Path(text) | DbusValue::Signature(text) => text.into(),
        DbusValue::Array(items) => items.into_iter().map(property_json).collect(),
        DbusValue::Struct(fields) => fields.into_iter().map(property_json).collect(),
        DbusValue::Dict(pairs) => {
            let entries: serde_json::Map<String, serde_json::Value> = pairs
                .into_iter()
                .filter_map(|(key, value)| Some((dict_key(&key)?, property_json(value))))
                .collect();
            serde_json::Value::Object(entries)
        }
    }
}

fn dict_key(value: &DbusValue) -> Option<String> {
    match value {
        DbusValue::Str(text) | DbusValue::Path(text) | DbusValue::Signature(text) => {
            Some(text.clone())
        }
        DbusValue::Bool(flag) => Some(flag.to_string()),
        DbusValue::Byte(number) => Some(number.to_string()),
        DbusValue::U32(number) => Some(number.to_string()),
        DbusValue::U64(number) => Some(number.to_string()),
        DbusValue::I32(number) => Some(number.to_string()),
        DbusValue::I64(number) => Some(number.to_string()),
        DbusValue::Variant(inner) => dict_key(inner),
        _ => None,
    }
}

fn power_action(name: &str) -> io::Result<crate::PowerAction> {
    crate::PowerAction::from_name(name).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "rt:systemd: unknown power action \"{name}\" (want PowerOff, Reboot, Suspend or Hibernate)"
            ),
        )
    })
}

static OPS: [OpDesc; 11] = [
    OpDesc::slow(Bytes::from_slice(b"op_systemd_probe"), probe),
    OpDesc::slow(Bytes::from_slice(b"op_systemd_notify"), notify),
    OpDesc::slow(Bytes::from_slice(b"op_systemd_status"), status),
    OpDesc::slow(Bytes::from_slice(b"op_systemd_unit_start"), unit_start),
    OpDesc::slow(Bytes::from_slice(b"op_systemd_unit_stop"), unit_stop),
    OpDesc::slow(Bytes::from_slice(b"op_systemd_unit_restart"), unit_restart),
    OpDesc::slow(Bytes::from_slice(b"op_systemd_units"), units),
    OpDesc::slow(
        Bytes::from_slice(b"op_systemd_unit_property"),
        unit_property,
    ),
    OpDesc::slow(Bytes::from_slice(b"op_systemd_sessions"), sessions),
    OpDesc::slow(Bytes::from_slice(b"op_systemd_can"), can),
    OpDesc::slow(Bytes::from_slice(b"op_systemd_power"), power),
];

/// The exported module table.
#[no_mangle]
pub static jsrex_plugin_v1: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(BUILD_ID.as_bytes()),
    specifier: Bytes::from_slice(b"rt:systemd"),
    ops: OPS.as_ptr(),
    op_count: OPS.len(),
    init: None,
    shutdown: None,
};

#[cfg(test)]
mod tests {
    use super::*;
    use rt_plugin::abi::{KIND_BOOL, KIND_STR, KIND_U32};

    fn call(func: unsafe extern "C" fn(*const Arg, usize, *mut Out), args: &[Arg]) -> Out {
        let mut out = Out {
            kind: rt_plugin::KIND_UNIT,
            num: 0.0,
            wide: 0,
            bytes: Bytes::EMPTY,
        };
        unsafe { func(args.as_ptr(), args.len(), &mut out) };
        out
    }

    fn string_arg(value: &'static [u8]) -> Arg {
        Arg {
            kind: KIND_STR,
            num: 0.0,
            wide: 0,
            bytes: Bytes::from_slice(value),
        }
    }

    #[test]
    fn probe_returns_a_boolean() {
        assert_eq!(call(probe, &[]).kind, KIND_BOOL);
    }

    #[test]
    fn an_unknown_power_action_is_an_error() {
        let out = call(can, &[string_arg(b"poweroff")]);
        assert_eq!(out.kind, rt_plugin::KIND_ERROR);
        assert!(unsafe { out.bytes.as_str() }.contains("poweroff"));
    }

    #[test]
    fn properties_become_json() {
        let value = property_json(DbusValue::Struct(vec![
            DbusValue::U32(1),
            DbusValue::Variant(Box::new(DbusValue::Str("active".to_string()))),
        ]));
        assert_eq!(value, serde_json::json!([1, "active"]));
    }

    #[test]
    fn u32_becomes_a_number() {
        let value = property_json(DbusValue::U32(7));
        assert_eq!(value, serde_json::json!(7));
        assert_eq!(KIND_U32, 2);
    }
}
