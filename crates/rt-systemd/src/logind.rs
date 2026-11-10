//! logind sessions and power actions (`org.freedesktop.login1.Manager`).

use std::io;

use rt_os::dbus::{Arg, Connection, Value};

use crate::bus;

const LIST_SESSIONS: &str = "ListSessions";

const WANTED_SESSION: &str = "a struct per session";
const WANTED_FIELD: &str = "a string session field";

/// One logind session, as `org.freedesktop.login1.Manager.ListSessions` reports
/// it (`a(susso)`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    /// The session id, e.g. `7`.
    pub id: String,
    /// The user id owning the session.
    pub uid: u32,
    /// The user name owning the session.
    pub user: String,
    /// The seat the session is attached to; empty when it is not on one.
    pub seat: String,
    /// The session object path, for follow-up property reads.
    pub path: String,
}

/// A logind power action: the member set of `org.freedesktop.login1.Manager`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerAction {
    /// Power the machine off.
    PowerOff,
    /// Reboot the machine.
    Reboot,
    /// Suspend to RAM.
    Suspend,
    /// Hibernate to disk.
    Hibernate,
}

impl PowerAction {
    /// The D-Bus member that performs this action (`PowerOff`, `Reboot`, …).
    pub fn name(self) -> &'static str {
        match self {
            PowerAction::PowerOff => "PowerOff",
            PowerAction::Reboot => "Reboot",
            PowerAction::Suspend => "Suspend",
            PowerAction::Hibernate => "Hibernate",
        }
    }

    /// The action a member name names; `None` for anything else.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "PowerOff" => Some(PowerAction::PowerOff),
            "Reboot" => Some(PowerAction::Reboot),
            "Suspend" => Some(PowerAction::Suspend),
            "Hibernate" => Some(PowerAction::Hibernate),
            _ => None,
        }
    }

    fn can_member(self) -> &'static str {
        match self {
            PowerAction::PowerOff => "CanPowerOff",
            PowerAction::Reboot => "CanReboot",
            PowerAction::Suspend => "CanSuspend",
            PowerAction::Hibernate => "CanHibernate",
        }
    }
}

/// Every session logind knows, in its order.
///
/// A machine without logind fails to connect, which is an `Err`: the JS wrapper
/// reports it rather than pretending there are no sessions.
pub fn sessions() -> io::Result<Vec<Session>> {
    let mut connection = Connection::system()?;
    let reply = connection.call_values(&bus::login_method(LIST_SESSIONS, &[]))?;
    let items = bus::first_array(LIST_SESSIONS, &reply, "an array of session structs")?;
    items.iter().map(session).collect()
}

/// Whether logind would allow `action` without a challenge.
///
/// The answer is logind's own vocabulary: `yes`, `no`, `na` or `challenge`.
pub fn can(action: PowerAction) -> io::Result<String> {
    let mut connection = Connection::system()?;
    let reply = connection.call_values(&bus::login_method(action.can_member(), &[]))?;
    bus::first_text(action.can_member(), &reply, "a yes/no/na/challenge string")
}

/// Ask logind to perform `action`.
///
/// `interactive` allows polkit to prompt for authentication; a greeter passes
/// `false` because nobody is there to answer a prompt.
pub fn power(action: PowerAction, interactive: bool) -> io::Result<()> {
    let mut connection = Connection::system()?;
    let args = [Arg::Bool(interactive)];
    connection.call_values(&bus::login_method(action.name(), &args))?;
    Ok(())
}

fn session(value: &Value) -> io::Result<Session> {
    let Value::Struct(fields) = value else {
        return Err(bus::unexpected(LIST_SESSIONS, WANTED_SESSION));
    };
    Ok(Session {
        id: bus::field_text(fields, 0, LIST_SESSIONS, WANTED_FIELD)?,
        uid: bus::field_u32(fields, 1, LIST_SESSIONS, "a uint32 session uid")?,
        user: bus::field_text(fields, 2, LIST_SESSIONS, WANTED_FIELD)?,
        seat: bus::field_text(fields, 3, LIST_SESSIONS, WANTED_FIELD)?,
        path: bus::field_text(fields, 4, LIST_SESSIONS, WANTED_FIELD)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_session() -> Value {
        Value::Struct(vec![
            Value::Str("7".to_string()),
            Value::U32(1000),
            Value::Str("anx".to_string()),
            Value::Str("seat0".to_string()),
            Value::Path("/org/freedesktop/login1/session/_37".to_string()),
        ])
    }

    const EVERY_ACTION: [PowerAction; 4] = [
        PowerAction::PowerOff,
        PowerAction::Reboot,
        PowerAction::Suspend,
        PowerAction::Hibernate,
    ];

    #[test]
    fn a_session_struct_maps_every_field() {
        let session = session(&sample_session()).expect("session");
        assert_eq!(session.id, "7");
        assert_eq!(session.uid, 1000);
        assert_eq!(session.user, "anx");
        assert_eq!(session.seat, "seat0");
        assert_eq!(session.path, "/org/freedesktop/login1/session/_37");
    }

    #[test]
    fn a_session_list_maps_each_entry() {
        let reply = [Value::Array(vec![sample_session(), sample_session()])];
        let items = bus::first_array(LIST_SESSIONS, &reply, WANTED_SESSION).expect("sessions");
        assert_eq!(items.len(), 2);
        assert_eq!(session(&items[0]).expect("session").uid, 1000);
    }

    #[test]
    fn a_session_struct_of_the_wrong_shape_is_an_error() {
        let missing_uid = Value::Struct(vec![
            Value::Str("7".to_string()),
            Value::Str("not a uid".to_string()),
        ]);
        assert!(session(&missing_uid).is_err());
        assert!(session(&Value::Str("not a struct".to_string())).is_err());
    }

    #[test]
    fn every_action_round_trips_through_its_member() {
        for action in EVERY_ACTION {
            assert_eq!(PowerAction::from_name(action.name()), Some(action));
        }
        assert_eq!(PowerAction::PowerOff.name(), "PowerOff");
        assert_eq!(PowerAction::Hibernate.name(), "Hibernate");
    }

    #[test]
    fn every_action_has_its_own_can_member() {
        let mut members: Vec<&str> = EVERY_ACTION.iter().map(|a| a.can_member()).collect();
        members.sort_unstable();
        members.dedup();
        assert_eq!(members.len(), EVERY_ACTION.len());
        assert_eq!(PowerAction::PowerOff.can_member(), "CanPowerOff");
        assert_eq!(PowerAction::Reboot.can_member(), "CanReboot");
        assert_eq!(PowerAction::Suspend.can_member(), "CanSuspend");
        assert_eq!(PowerAction::Hibernate.can_member(), "CanHibernate");
    }

    #[test]
    fn a_lowercase_or_unknown_name_is_not_an_action() {
        assert_eq!(PowerAction::from_name("poweroff"), None);
        assert_eq!(PowerAction::from_name(""), None);
        assert_eq!(PowerAction::from_name("Halt"), None);
    }

    #[test]
    #[ignore = "needs a live system bus"]
    fn live_sessions_works_or_reports_a_clear_error() {
        match sessions() {
            Ok(sessions) => {
                eprintln!("sessions={}", sessions.len());
                for session in &sessions {
                    eprintln!(
                        "  {} {} {} {}",
                        session.id, session.uid, session.user, session.seat
                    );
                }
            }
            Err(error) => {
                assert!(!error.to_string().is_empty());
                eprintln!("sessions unavailable: {error}");
            }
        }
    }

    #[test]
    #[ignore = "needs a live system bus"]
    fn live_can_reports_a_power_state() {
        for action in EVERY_ACTION {
            let answer = can(action).expect("Can* call");
            assert!(!answer.is_empty());
            eprintln!("{}={answer}", action.can_member());
        }
    }
}
