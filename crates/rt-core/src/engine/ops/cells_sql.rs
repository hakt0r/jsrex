use std::cell::RefCell;
use std::io;
use std::rc::Rc;

use deno_core::op2;
use deno_core::serde::Deserialize;
use deno_core::OpState;
use serde_json::Value;

use rt_cells::{Migration, SqlRows, SqlStatement, SqlValue};

use super::super::RuntimeState;
use super::cells::worker_failed;
use super::cells_reply::CommitReply;

#[derive(Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct StatementArgs {
    sql: String,
    #[serde(default)]
    params: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct MigrationArgs {
    version: u32,
    sql: String,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct SqlReply {
    columns: Vec<String>,
    rows: Vec<Vec<Value>>,
    truncated: bool,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct MigrateReply {
    version: u32,
    seq: u64,
    cv: u64,
}

#[op2]
#[serde]
pub(crate) async fn op_cell_sql_batch(
    state: Rc<RefCell<OpState>>,
    handle: u32,
    #[string] owner: String,
    #[bigint] epoch: u64,
    #[serde] statements: Vec<StatementArgs>,
) -> Result<CommitReply, io::Error> {
    let cell = state.borrow().borrow::<RuntimeState>().cells.get(handle)?;
    let statements = statements
        .into_iter()
        .map(StatementArgs::into_statement)
        .collect::<io::Result<Vec<_>>>()?;
    let commit =
        tokio::task::spawn_blocking(move || cell.sql_batch_with(&owner, epoch, &statements))
            .await
            .map_err(worker_failed)??;
    Ok(CommitReply::from(commit))
}

#[op2]
#[serde]
pub(crate) async fn op_cell_sql_query(
    state: Rc<RefCell<OpState>>,
    handle: u32,
    #[string] sql: String,
    #[serde] params: Vec<Value>,
    read_only: bool,
    limit: u32,
) -> Result<SqlReply, io::Error> {
    let cell = state.borrow().borrow::<RuntimeState>().cells.get(handle)?;
    let params = params
        .into_iter()
        .map(to_value)
        .collect::<io::Result<Vec<_>>>()?;
    let limit = limit as usize;
    tokio::task::spawn_blocking(move || match (read_only, limit) {
        (true, limit) => cell.sql_query_read_only(&sql, &params, limit),
        (false, 0) => cell.sql_query(&sql, &params),
        (false, limit) => cell.sql_query_limited(&sql, &params, limit),
    })
    .await
    .map_err(worker_failed)?
    .map(SqlReply::from)
}

#[op2]
#[serde]
pub(crate) async fn op_cell_sql_migrate(
    state: Rc<RefCell<OpState>>,
    handle: u32,
    #[string] owner: String,
    #[bigint] epoch: u64,
    #[serde] migrations: Vec<MigrationArgs>,
) -> Result<MigrateReply, io::Error> {
    let cell = state.borrow().borrow::<RuntimeState>().cells.get(handle)?;
    let migrations = migrations
        .into_iter()
        .map(MigrationArgs::into_migration)
        .collect::<Vec<_>>();
    tokio::task::spawn_blocking(move || {
        let version = cell.sql_migrate_with(&owner, epoch, &migrations)?;
        Ok(MigrateReply {
            version,
            seq: cell.seq(),
            cv: cell.cv(),
        })
    })
    .await
    .map_err(worker_failed)?
}

impl StatementArgs {
    fn into_statement(self) -> io::Result<SqlStatement> {
        let params = self
            .params
            .into_iter()
            .map(to_value)
            .collect::<io::Result<Vec<_>>>()?;
        Ok(SqlStatement {
            sql: self.sql,
            params,
        })
    }
}

impl MigrationArgs {
    fn into_migration(self) -> Migration {
        Migration {
            version: self.version,
            sql: self.sql,
        }
    }
}

impl From<SqlRows> for SqlReply {
    fn from(rows: SqlRows) -> Self {
        Self {
            columns: rows.columns,
            rows: rows
                .rows
                .into_iter()
                .map(|row| row.into_iter().map(to_json).collect())
                .collect(),
            truncated: rows.truncated,
        }
    }
}

fn to_value(value: Value) -> io::Result<SqlValue> {
    match value {
        Value::Null => Ok(SqlValue::Null),
        Value::Bool(flag) => Ok(SqlValue::Int(i64::from(flag))),
        Value::Number(number) => number
            .as_i64()
            .map(SqlValue::Int)
            .or_else(|| number.as_f64().map(SqlValue::Real))
            .ok_or_else(|| invalid_param("a number that is not finite")),
        Value::String(text) => Ok(SqlValue::Text(text)),
        Value::Array(items) => items
            .into_iter()
            .map(byte)
            .collect::<io::Result<Vec<u8>>>()
            .map(SqlValue::Blob),
        other => Err(invalid_param(&format!("an unsupported value ({other})"))),
    }
}

fn to_json(value: SqlValue) -> Value {
    match value {
        SqlValue::Null => Value::Null,
        SqlValue::Int(number) => Value::from(number),
        SqlValue::Real(number) => Value::from(number),
        SqlValue::Text(text) => Value::from(text),
        SqlValue::Blob(bytes) => Value::from(bytes),
    }
}

fn byte(value: Value) -> io::Result<u8> {
    value
        .as_u64()
        .and_then(|number| u8::try_from(number).ok())
        .ok_or_else(|| invalid_param("a blob byte outside 0..=255"))
}

fn invalid_param(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("rt-cells: sql parameter must be {what}"),
    )
}
