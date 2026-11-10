//! SQL cells over the real wire: the owner commits changesets, a replica applies
//! them, and the migration reaches the replica without ever running locally.

use crate::node::{read_value, schema, wait_seq_equal, wait_value, Node, TTL_LONG};
use crate::scenarios::{ack_write, deadline, key, value};
use crate::support::{check, free_port, Check, Outcome};

pub fn replicate() -> Outcome {
    replicate_inner().unwrap_or_else(Outcome::fail)
}

fn replicate_inner() -> Check<Outcome> {
    let owner_port = free_port();
    let replica_port = free_port();
    let mut replica = Node::spawn_sql("sql-replica", "replica", replica_port, None, TTL_LONG)?;
    replica.wait_up(deadline(10))?;
    let mut owner = Node::spawn_sql(
        "sql-owner",
        "owner",
        owner_port,
        Some(replica_port),
        TTL_LONG,
    )?;
    owner.wait_up(deadline(10))?;

    for index in 0..4 {
        ack_write(owner_port, index)?;
        let immediate = read_value(replica_port, &key(index))?;
        check(
            immediate.as_deref() == Some(value(index).as_str()),
            format!(
                "replica had not applied {} when the owner acked: {immediate:?}",
                key(index)
            ),
        )?;
    }
    for index in 0..4 {
        wait_value(replica_port, &key(index), &value(index), deadline(10))?;
    }
    let version = schema(replica_port)?;
    check(
        version == 1,
        format!("replica schema version is {version}, expected the migrated 1"),
    )?;
    let (seq, cv) = wait_seq_equal(owner_port, replica_port, deadline(10))?;
    Ok(Outcome::pass(format!(
        "SQL changesets replicated; the migration reached the replica without running (v{version}, seq={seq} cv={cv})"
    )))
}
