//! D-Bus side of the desktop surface: the XDG portals, with `org.freedesktop`
//! fallbacks, over the crate's own minimal D-Bus client (`crate::dbus`).
//!
//! Interfaces (researched against the portal docs and the notifications spec):
//!
//! * `org.freedesktop.portal.OpenURI.OpenURI(parent_window s, uri s, options
//!   a{sv}) -> handle o` on `org.freedesktop.portal.Desktop` /
//!   `/org/freedesktop/portal/desktop`. Note the spec: `file://` URIs are
//!   explicitly unsupported here, which is why a local path falls through to
//!   `xdg-open`.
//! * `org.freedesktop.portal.Notification.AddNotification(id s, notification
//!   a{sv})` on the same bus name/path. The notification dict carries `title`
//!   and `body`.
//! * Fallbacks: `xdg-open` for opening, and the classic
//!   `org.freedesktop.Notifications.Notify(app_name s, replaces_id u, app_icon
//!   s, summary s, body s, actions as, hints a{sv}, expire_timeout i) -> id u`.

use std::io;
use std::process::Command;

use super::uri;
use crate::dbus::{Arg, Call, Connection};

const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const OPEN_URI_IFACE: &str = "org.freedesktop.portal.OpenURI";
const NOTIFICATION_IFACE: &str = "org.freedesktop.portal.Notification";

const NOTIFY_DEST: &str = "org.freedesktop.Notifications";
const NOTIFY_PATH: &str = "/org/freedesktop/Notifications";
const NOTIFY_IFACE: &str = "org.freedesktop.Notifications";
const APP_NAME: &str = "jsrex";

/// The notification id reused on each call, so a second `notify` updates the
/// existing notification rather than stacking a new one. Portal-provided.
pub const NOTIFICATION_ID: &str = "jsrex";

/// The `title`/`body` fields both the portal dict and the freedesktop `Notify`
/// call carry. Pure and ordered so it is testable without a bus.
pub fn notification_fields(title: &str, body: &str) -> Vec<(String, String)> {
    vec![
        ("title".to_string(), title.to_string()),
        ("body".to_string(), body.to_string()),
    ]
}

/// Open `target` through the portal, falling back to `xdg-open`.
pub fn open(target: &str) -> io::Result<()> {
    let uri = uri::to_uri(target);
    match portal_open_uri(&uri) {
        Ok(()) => Ok(()),
        Err(_) => xdg_open(target),
    }
}

/// Notify through the portal, falling back to `org.freedesktop.Notifications`.
pub fn notify(title: &str, body: &str) -> io::Result<()> {
    let fields = notification_fields(title, body);
    match portal_notify(&fields) {
        Ok(()) => Ok(()),
        Err(_) => freedesktop_notify(title, body),
    }
}

fn portal_open_uri(uri: &str) -> io::Result<()> {
    let connection = &mut Connection::session()?;
    let args = [Arg::Str(""), Arg::Str(uri), Arg::Dict(&[])];
    let call = Call {
        destination: PORTAL_DEST,
        path: PORTAL_PATH,
        interface: OPEN_URI_IFACE,
        member: "OpenURI",
        args: &args,
    };
    connection.call(&call)
}

fn portal_notify(fields: &[(String, String)]) -> io::Result<()> {
    let connection = &mut Connection::session()?;
    let entries: Vec<(&str, Arg)> = fields
        .iter()
        .map(|(key, value)| (key.as_str(), Arg::Str(value.as_str())))
        .collect();
    let args = [Arg::Str(NOTIFICATION_ID), Arg::Dict(&entries)];
    let call = Call {
        destination: PORTAL_DEST,
        path: PORTAL_PATH,
        interface: NOTIFICATION_IFACE,
        member: "AddNotification",
        args: &args,
    };
    connection.call(&call)
}

fn freedesktop_notify(title: &str, body: &str) -> io::Result<()> {
    let connection = &mut Connection::session()?;
    let args = [
        Arg::Str(APP_NAME),
        Arg::U32(0),
        Arg::Str(""),
        Arg::Str(title),
        Arg::Str(body),
        Arg::StrArray(&[]),
        Arg::Dict(&[]),
        Arg::I32(-1),
    ];
    let call = Call {
        destination: NOTIFY_DEST,
        path: NOTIFY_PATH,
        interface: NOTIFY_IFACE,
        member: "Notify",
        args: &args,
    };
    connection.call(&call)
}

fn xdg_open(target: &str) -> io::Result<()> {
    let status = Command::new("xdg-open").arg(target).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("rt:desktop: xdg-open: {status}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_fields_carry_title_and_body() {
        let fields = notification_fields("Heads up", "the build is done");
        assert_eq!(
            fields,
            vec![
                ("title".to_string(), "Heads up".to_string()),
                ("body".to_string(), "the build is done".to_string()),
            ]
        );
    }

    #[test]
    fn notification_id_is_stable() {
        assert_eq!(NOTIFICATION_ID, "jsrex");
    }
}
