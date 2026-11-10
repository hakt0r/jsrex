//! What the manager, unit and logind calls share: destinations, the
//! `Properties.Get` shape, and the error for a reply of the wrong shape.

use std::io;

use rt_os::dbus::{Arg, Call, Value};

pub(crate) const MANAGER_DESTINATION: &str = "org.freedesktop.systemd1";
pub(crate) const MANAGER_PATH: &str = "/org/freedesktop/systemd1";
pub(crate) const MANAGER: &str = "org.freedesktop.systemd1.Manager";
pub(crate) const UNIT: &str = "org.freedesktop.systemd1.Unit";
pub(crate) const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
pub(crate) const GET: &str = "Get";

pub(crate) const LOGIN_DESTINATION: &str = "org.freedesktop.login1";
pub(crate) const LOGIN_PATH: &str = "/org/freedesktop/login1";
pub(crate) const LOGIN_MANAGER: &str = "org.freedesktop.login1.Manager";

pub(crate) fn manager_call<'a>(
    interface: &'a str,
    member: &'a str,
    args: &'a [Arg<'a>],
) -> Call<'a> {
    Call {
        destination: MANAGER_DESTINATION,
        path: MANAGER_PATH,
        interface,
        member,
        args,
    }
}

pub(crate) fn manager_method<'a>(member: &'a str, args: &'a [Arg<'a>]) -> Call<'a> {
    manager_call(MANAGER, member, args)
}

pub(crate) fn login_method<'a>(member: &'a str, args: &'a [Arg<'a>]) -> Call<'a> {
    Call {
        destination: LOGIN_DESTINATION,
        path: LOGIN_PATH,
        interface: LOGIN_MANAGER,
        member,
        args,
    }
}

pub(crate) fn properties_call<'a>(path: &'a str, args: &'a [Arg<'a>]) -> Call<'a> {
    Call {
        destination: MANAGER_DESTINATION,
        path,
        interface: PROPERTIES,
        member: GET,
        args,
    }
}

pub(crate) fn first_text(member: &str, reply: &[Value], wanted: &str) -> io::Result<String> {
    reply
        .first()
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| unexpected(member, wanted))
}

pub(crate) fn first_array<'a>(
    member: &str,
    reply: &'a [Value],
    wanted: &str,
) -> io::Result<&'a [Value]> {
    match reply.first() {
        Some(Value::Array(items)) => Ok(items),
        _ => Err(unexpected(member, wanted)),
    }
}

pub(crate) fn field_text(
    fields: &[Value],
    at: usize,
    member: &str,
    wanted: &str,
) -> io::Result<String> {
    fields
        .get(at)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| unexpected(member, wanted))
}

pub(crate) fn field_u32(
    fields: &[Value],
    at: usize,
    member: &str,
    wanted: &str,
) -> io::Result<u32> {
    fields
        .get(at)
        .and_then(Value::as_u32)
        .ok_or_else(|| unexpected(member, wanted))
}

pub(crate) fn unexpected(member: &str, wanted: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{member} reply did not carry {wanted}"),
    )
}
