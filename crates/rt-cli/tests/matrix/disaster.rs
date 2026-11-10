//! Disaster recovery: a frozen owner that resumes, two processes contending for
//! one cell directory, and a one-way link that heals.

use std::time::Duration;

use crate::node::{
    health, promote_until, read_value, resync, wait_seq_equal, wait_value, write_key, Node,
    TTL_LONG, TTL_SHORT,
};
use crate::proxy::Proxy;
use crate::scenarios::{ack_write, deadline, key, sleep, value};
use crate::support::{check, free_port, unique_dir, Check, Outcome};

const LONG_TIMEOUT: Duration = Duration::from_millis(8000);
const SHORT_TIMEOUT: Duration = Duration::from_millis(3000);

pub fn frozen_owner_resumes() -> Outcome {
    frozen_inner().unwrap_or_else(Outcome::fail)
}

pub fn shared_directory() -> Outcome {
    shared_inner().unwrap_or_else(Outcome::fail)
}

pub fn upstream_partition() -> Outcome {
    upstream_inner().unwrap_or_else(Outcome::fail)
}

fn frozen_inner() -> Check<Outcome> {
    let replica_port = free_port();
    let owner_port = free_port();
    let mut replica = Node::spawn("frozen-replica", "replica", replica_port, None, TTL_SHORT)?;
    replica.wait_up(deadline(10))?;
    let mut owner = Node::spawn(
        "frozen-owner",
        "owner",
        owner_port,
        Some(replica_port),
        TTL_SHORT,
    )?;
    owner.wait_up(deadline(10))?;

    ack_write(owner_port, 0)?;
    wait_value(replica_port, &key(0), &value(0), deadline(10))?;

    owner.pause();
    sleep(Duration::from_millis(u64::from(TTL_SHORT) + 300));
    let epoch = promote_until(replica_port, deadline(6))?;
    owner.resume();
    sleep(Duration::from_millis(300));

    let frozen = write_key(owner_port, &key(1), &value(1), SHORT_TIMEOUT);
    check(
        !matches!(&frozen, Ok(reply) if reply.status == 200),
        "the frozen owner acked a write after resuming without its lease",
    )?;

    let reply = resync(owner_port, LONG_TIMEOUT).map_err(|error| format!("resync: {error}"))?;
    check(
        reply.status == 200,
        format!("resync: {} {}", reply.status, reply.body),
    )?;
    let (seq, cv) = wait_seq_equal(owner_port, replica_port, deadline(10))?;
    check(
        read_value(owner_port, &key(0))?.as_deref() == Some(value(0).as_str()),
        "the resumed owner lost the acked key",
    )?;
    check(
        read_value(owner_port, &key(1))?.is_none(),
        "the resumed owner kept its unacked write",
    )?;
    check(
        health(owner_port)?.epoch == epoch,
        "the resumed owner did not adopt the peer epoch",
    )?;
    Ok(Outcome::pass(format!(
        "SIGSTOP past the lease, peer promoted to epoch {epoch}; resumed owner fenced and resynced to seq {seq} cv {cv}"
    )))
}

fn shared_inner() -> Check<Outcome> {
    let dir = unique_dir("shared-cell");
    let first_port = free_port();
    let second_port = free_port();
    let mut first = Node::spawn_at(dir.clone(), "first", "owner", first_port, None, TTL_LONG)?;
    first.wait_up(deadline(10))?;

    let mut second = Node::spawn_at(dir.clone(), "second", "owner", second_port, None, TTL_LONG)?;
    let blocked = second.wait_up(deadline(6));
    check(
        blocked.is_err(),
        "a second writer opened the same cell directory",
    )?;
    let message = blocked.err().unwrap_or_default();
    check(
        message.contains("locked by pid"),
        format!("the second writer failed without naming the lock: {message}"),
    )?;

    drop(second);
    drop(first);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(Outcome::pass(
        "the second process refused the locked cell directory and named the holder's pid",
    ))
}

fn upstream_inner() -> Check<Outcome> {
    let replica_port = free_port();
    let owner_port = free_port();
    let proxy = Proxy::start(replica_port).map_err(|error| format!("proxy: {error}"))?;
    let mut replica = Node::spawn("asym-replica", "replica", replica_port, None, TTL_LONG)?;
    replica.wait_up(deadline(10))?;
    let mut owner = Node::spawn(
        "asym-owner",
        "owner",
        owner_port,
        Some(proxy.port),
        TTL_LONG,
    )?;
    owner.wait_up(deadline(10))?;

    ack_write(owner_port, 0)?;
    wait_value(replica_port, &key(0), &value(0), deadline(10))?;

    proxy.block_upstream(true);
    let blocked = write_key(owner_port, &key(1), &value(1), SHORT_TIMEOUT);
    check(
        !matches!(&blocked, Ok(reply) if reply.status == 200),
        "the owner acked while its uplink was severed",
    )?;
    proxy.block_upstream(false);
    sleep(Duration::from_millis(300));

    let healed = write_key(owner_port, &key(2), &value(2), SHORT_TIMEOUT)
        .map_err(|error| format!("healed write: {error}"))?;
    check(
        healed.status == 200,
        format!("healed write: {} {}", healed.status, healed.body),
    )?;
    wait_value(replica_port, &key(2), &value(2), deadline(10))?;
    let (seq, cv) = wait_seq_equal(owner_port, replica_port, deadline(10))?;
    check(
        read_value(replica_port, &key(0))?.as_deref() == Some(value(0).as_str()),
        "the replica lost the acknowledged key after the link healed",
    )?;
    Ok(Outcome::pass(format!(
        "one-way link severed the owner's uplink; the write was refused, then healed writes converged (seq {seq} cv {cv})"
    )))
}
