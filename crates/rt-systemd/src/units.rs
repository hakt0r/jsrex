//! Unit listing and single-property reads: `ListUnits`, `GetUnit` and
//! `org.freedesktop.DBus.Properties.Get` on the unit's object path.

use std::io;

use rt_os::dbus::{Arg, Connection, Value};

use crate::bus;

const LIST_UNITS: &str = "ListUnits";
const GET_UNIT: &str = "GetUnit";

const WANTED_UNIT: &str = "a struct per unit";
const WANTED_FIELD: &str = "a string unit field";

const UNKNOWN_PROPERTY: &str = "UnknownProperty";
const NO_SUCH_UNIT: &str = "NoSuchUnit";

/// One unit the manager knows, as `ListUnits` reports it (`a(ssssssouso)`).
///
/// The trailing job fields (`u`, `s`, `o`) are consumed by the decoder but not
/// exposed: [`crate::status`] carries the job list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    /// The unit name, e.g. `cups.service`.
    pub name: String,
    /// The description systemd read from the unit file.
    pub description: String,
    /// The load state (`loaded`, `not-found`, `error`, …).
    pub load: String,
    /// The active state (`active`, `inactive`, `failed`, …).
    pub active: String,
    /// The sub state (`running`, `dead`, `exited`, …).
    pub sub: String,
    /// The unit this one follows; empty when it is not an alias.
    pub following: String,
    /// The unit's object path, for follow-up property reads.
    pub object: String,
}

/// Every unit the manager knows, in systemd's order.
///
/// One `ListUnits` call: cheap enough for a boot splash to poll.
pub fn units() -> io::Result<Vec<Unit>> {
    let mut connection = Connection::system()?;
    let reply = connection.call_values(&bus::manager_method(LIST_UNITS, &[]))?;
    let items = bus::first_array(LIST_UNITS, &reply, "an array of unit structs")?;
    items.iter().map(unit).collect()
}

/// Read `property` from `unit`'s `org.freedesktop.systemd1.Unit` interface.
///
/// `GetUnit` resolves the name to an object path, then `Properties.Get` returns
/// a variant. A property (or unit) systemd does not have is `Ok(None)`; a bus
/// failure or a reply of another shape is an `Err`.
pub fn unit_property(unit: &str, property: &str) -> io::Result<Option<Value>> {
    let mut connection = Connection::system()?;
    let Some(path) = unit_path(&mut connection, unit)? else {
        return Ok(None);
    };
    let args = [Arg::Str(bus::UNIT), Arg::Str(property)];
    let call = bus::properties_call(&path, &args);
    match connection.call_values(&call) {
        Ok(reply) => Ok(reply.first().map(property_value)),
        Err(error) if absent(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

fn unit_path(connection: &mut Connection, unit: &str) -> io::Result<Option<String>> {
    let args = [Arg::Str(unit)];
    let call = bus::manager_method(GET_UNIT, &args);
    match connection.call_values(&call) {
        Ok(reply) => bus::first_text(GET_UNIT, &reply, "a unit object path").map(Some),
        Err(error) if absent(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

fn property_value(value: &Value) -> Value {
    match value {
        Value::Variant(inner) => property_value(inner),
        other => other.clone(),
    }
}

// The in-tree D-Bus client flattens an error reply into one `io::Error` whose
// message is `<name>: <text>`, so the name is matched inside that message.
fn absent(error: &io::Error) -> bool {
    let text = error.to_string();
    text.contains(UNKNOWN_PROPERTY) || text.contains(NO_SUCH_UNIT)
}

fn unit(value: &Value) -> io::Result<Unit> {
    let Value::Struct(fields) = value else {
        return Err(bus::unexpected(LIST_UNITS, WANTED_UNIT));
    };
    Ok(Unit {
        name: bus::field_text(fields, 0, LIST_UNITS, WANTED_FIELD)?,
        description: bus::field_text(fields, 1, LIST_UNITS, WANTED_FIELD)?,
        load: bus::field_text(fields, 2, LIST_UNITS, WANTED_FIELD)?,
        active: bus::field_text(fields, 3, LIST_UNITS, WANTED_FIELD)?,
        sub: bus::field_text(fields, 4, LIST_UNITS, WANTED_FIELD)?,
        following: bus::field_text(fields, 5, LIST_UNITS, WANTED_FIELD)?,
        object: bus::field_text(fields, 6, LIST_UNITS, WANTED_FIELD)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_unit() -> Value {
        Value::Struct(vec![
            Value::Str("cups.service".to_string()),
            Value::Str("CUPS Scheduler".to_string()),
            Value::Str("loaded".to_string()),
            Value::Str("active".to_string()),
            Value::Str("running".to_string()),
            Value::Str(String::new()),
            Value::Path("/org/freedesktop/systemd1/unit/cups_2eservice".to_string()),
            Value::U32(0),
            Value::Str(String::new()),
            Value::Path("/".to_string()),
        ])
    }

    #[test]
    fn a_unit_struct_maps_the_exposed_fields() {
        let unit = unit(&sample_unit()).expect("unit");
        assert_eq!(unit.name, "cups.service");
        assert_eq!(unit.description, "CUPS Scheduler");
        assert_eq!(unit.load, "loaded");
        assert_eq!(unit.active, "active");
        assert_eq!(unit.sub, "running");
        assert_eq!(unit.following, "");
        assert_eq!(unit.object, "/org/freedesktop/systemd1/unit/cups_2eservice");
    }

    #[test]
    fn a_unit_list_maps_each_entry() {
        let reply = [Value::Array(vec![sample_unit(), sample_unit()])];
        let items =
            bus::first_array(LIST_UNITS, &reply, "an array of unit structs").expect("units");
        assert_eq!(items.len(), 2);
        assert_eq!(unit(&items[1]).expect("unit").name, "cups.service");
    }

    #[test]
    fn a_short_unit_struct_is_an_error() {
        let short = Value::Struct(vec![Value::Str("cups.service".to_string())]);
        assert!(unit(&short).is_err());
        assert!(unit(&Value::Str("not a struct".to_string())).is_err());
    }

    #[test]
    fn a_property_variant_unwraps_to_its_value() {
        let variant = Value::Variant(Box::new(Value::Variant(Box::new(Value::Str(
            "active".to_string(),
        )))));
        assert_eq!(property_value(&variant), Value::Str("active".to_string()));
        assert_eq!(
            property_value(&Value::U32(3)),
            Value::U32(3),
            "a bare value passes through"
        );
    }

    #[test]
    fn only_absent_property_errors_are_none() {
        let unknown = io::Error::other(
            "rt:desktop: dbus: org.freedesktop.DBus.Error.UnknownProperty: Unknown interface",
        );
        let missing =
            io::Error::other("rt:desktop: dbus: org.freedesktop.systemd1.NoSuchUnit: Unit x");
        let refused = io::Error::other("rt:desktop: dbus: org.freedesktop.DBus.Error.AccessDenied");
        assert!(absent(&unknown));
        assert!(absent(&missing));
        assert!(!absent(&refused));
    }

    #[test]
    #[ignore = "needs a live system bus"]
    fn live_units_returns_at_least_one_unit() {
        let units = units().expect("system bus");
        assert!(!units.is_empty());
        eprintln!(
            "units={} first={} {} {}/{}",
            units.len(),
            units[0].name,
            units[0].load,
            units[0].active,
            units[0].sub
        );
    }

    #[test]
    #[ignore = "needs a live system bus"]
    fn live_unit_property_reads_active_state_and_reports_unknown() {
        let active = unit_property("dbus.service", "ActiveState").expect("property");
        assert!(matches!(active, Some(Value::Str(_))));
        eprintln!("dbus.service ActiveState={active:?}");

        let unknown = unit_property("dbus.service", "NoSuchProperty").expect("unknown");
        assert_eq!(unknown, None);
        eprintln!("dbus.service NoSuchProperty={unknown:?}");

        let missing_unit = unit_property("no-such-unit-xyz.service", "ActiveState").expect("unit");
        assert_eq!(missing_unit, None);
        eprintln!("no-such-unit-xyz ActiveState={missing_unit:?}");
    }
}
