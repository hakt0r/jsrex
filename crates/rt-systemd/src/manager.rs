//! The manager snapshot and job submission
//! (`org.freedesktop.systemd1.Manager`).

use std::io;

use rt_os::dbus::{Arg, Connection, Value};

use crate::bus;

const SYSTEM_STATE: &str = "SystemState";
const LIST_JOBS: &str = "ListJobs";
const START_UNIT: &str = "StartUnit";
const STOP_UNIT: &str = "StopUnit";
const RESTART_UNIT: &str = "RestartUnit";

const WANTED_JOB: &str = "a struct per job";
const WANTED_FIELD: &str = "a string job field";

/// One queued systemd job, as `org.freedesktop.systemd1.Manager.ListJobs`
/// reports it (`a(usssoo)`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    /// The numeric job id.
    pub id: u32,
    /// The unit the job acts on, e.g. `cups.service`.
    pub unit: String,
    /// The job type, e.g. `start`.
    pub kind: String,
    /// The job state, e.g. `running`.
    pub state: String,
    /// The job object path.
    pub job: String,
    /// The unit object path.
    pub unit_path: String,
}

/// The manager's current view: its `SystemState` and queued jobs.
///
/// This is a read-only snapshot; polling it is the intended use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// The manager state (`running`, `degraded`, `maintenance`, …).
    pub state: String,
    /// Jobs queued at the time of the call.
    pub jobs: Vec<Job>,
}

/// Read the manager's `SystemState` and its current job list.
///
/// Two short synchronous method calls: the dashboard/boot-splash path polls it.
pub fn status() -> io::Result<Status> {
    let mut connection = Connection::system()?;
    let state = fetch_state(&mut connection)?;
    let jobs = fetch_jobs(&mut connection)?;
    Ok(Status { state, jobs })
}

/// Start `unit`, returning the job object path.
///
/// `mode` is the systemd job mode (`replace`, `fail`, `replace-irreversibly`, …);
/// `rt:systemd` defaults it to `replace`.
pub fn start_unit(unit: &str, mode: &str) -> io::Result<String> {
    unit_control(START_UNIT, unit, mode)
}

/// Stop `unit`, returning the job object path.
pub fn stop_unit(unit: &str, mode: &str) -> io::Result<String> {
    unit_control(STOP_UNIT, unit, mode)
}

/// Restart `unit`, returning the job object path.
pub fn restart_unit(unit: &str, mode: &str) -> io::Result<String> {
    unit_control(RESTART_UNIT, unit, mode)
}

fn fetch_state(connection: &mut Connection) -> io::Result<String> {
    let args = [Arg::Str(bus::MANAGER), Arg::Str(SYSTEM_STATE)];
    let reply = connection.call_values(&bus::manager_call(bus::PROPERTIES, bus::GET, &args))?;
    bus::first_text(bus::GET, &reply, "a string variant")
}

fn fetch_jobs(connection: &mut Connection) -> io::Result<Vec<Job>> {
    let reply = connection.call_values(&bus::manager_method(LIST_JOBS, &[]))?;
    let items = bus::first_array(LIST_JOBS, &reply, "an array of job structs")?;
    items.iter().map(job).collect()
}

fn unit_control(member: &str, unit: &str, mode: &str) -> io::Result<String> {
    let args = [Arg::Str(unit), Arg::Str(mode)];
    let mut connection = Connection::system()?;
    let reply = connection.call_values(&bus::manager_method(member, &args))?;
    bus::first_text(member, &reply, "a job object path")
}

fn job(value: &Value) -> io::Result<Job> {
    let Value::Struct(fields) = value else {
        return Err(bus::unexpected(LIST_JOBS, WANTED_JOB));
    };
    Ok(Job {
        id: bus::field_u32(fields, 0, LIST_JOBS, "a uint32 job id")?,
        unit: bus::field_text(fields, 1, LIST_JOBS, WANTED_FIELD)?,
        kind: bus::field_text(fields, 2, LIST_JOBS, WANTED_FIELD)?,
        state: bus::field_text(fields, 3, LIST_JOBS, WANTED_FIELD)?,
        job: bus::field_text(fields, 4, LIST_JOBS, WANTED_FIELD)?,
        unit_path: bus::field_text(fields, 5, LIST_JOBS, WANTED_FIELD)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_job() -> Value {
        Value::Struct(vec![
            Value::U32(7),
            Value::Str("cups.service".to_string()),
            Value::Str("start".to_string()),
            Value::Str("running".to_string()),
            Value::Path("/org/freedesktop/systemd1/job/7".to_string()),
            Value::Path("/org/freedesktop/systemd1/unit/cups_2eservice".to_string()),
        ])
    }

    #[test]
    fn a_job_struct_maps_every_field() {
        let job = job(&sample_job()).expect("job");
        assert_eq!(job.id, 7);
        assert_eq!(job.unit, "cups.service");
        assert_eq!(job.kind, "start");
        assert_eq!(job.state, "running");
        assert_eq!(job.job, "/org/freedesktop/systemd1/job/7");
        assert_eq!(
            job.unit_path,
            "/org/freedesktop/systemd1/unit/cups_2eservice"
        );
    }

    #[test]
    fn a_job_list_maps_each_entry() {
        let reply = [Value::Array(vec![sample_job(), sample_job()])];
        let items = bus::first_array(LIST_JOBS, &reply, WANTED_JOB).expect("jobs");
        assert_eq!(items.len(), 2);
        assert_eq!(job(&items[0]).expect("job").id, 7);
    }

    #[test]
    fn a_reply_of_the_wrong_shape_is_an_error() {
        assert!(job(&Value::Str("not a struct".to_string())).is_err());
        assert!(bus::first_array(LIST_JOBS, &[Value::Str("x".to_string())], WANTED_JOB).is_err());
        assert!(bus::first_text(bus::GET, &[Value::U32(1)], "a string variant").is_err());
    }

    #[test]
    #[ignore = "needs a live system bus"]
    fn live_status_reports_a_system_state() {
        let status = status().expect("system bus");
        assert!(!status.state.is_empty());
        eprintln!("state={} jobs={}", status.state, status.jobs.len());
    }
}
