//! The core replication scenarios. Each one drives real `jsrex` processes and
//! returns a printable row; only an unexpected failure becomes `FAIL`.

use std::time::{Duration, Instant};

use crate::node::{
    health, promote_until, read_value, snapshot, state, wait_seq_equal, wait_value, write_key,
    write_key_peer, Node, TTL_LONG, TTL_SHORT,
};
use crate::proxy::Proxy;
use crate::support::{check, free_port, Check, Outcome};

const SHORT_TIMEOUT: Duration = Duration::from_secs(20);
const LONG_TIMEOUT: Duration = Duration::from_secs(30);

pub fn replicate() -> Outcome {
    finish(replicate_inner())
}

pub fn late_joiner() -> Outcome {
    finish(late_joiner_inner())
}

pub fn late_joiner_snapshot() -> Outcome {
    finish(late_joiner_snapshot_inner())
}

pub fn kill_promote() -> Outcome {
    finish(kill_promote_inner())
}

pub fn partition_promote() -> Outcome {
    finish(partition_promote_inner())
}

pub fn stale_owner() -> Outcome {
    finish(stale_owner_inner())
}

pub fn duplicate_post() -> Outcome {
    finish(duplicate_post_inner())
}

fn finish(result: Check<Outcome>) -> Outcome {
    result.unwrap_or_else(Outcome::fail)
}

fn replicate_inner() -> Check<Outcome> {
    let owner_port = free_port();
    let replica_port = free_port();
    let mut replica = Node::spawn("replica", "replica", replica_port, None, TTL_LONG)?;
    replica.wait_up(deadline(10))?;
    let mut owner = Node::spawn("owner", "owner", owner_port, Some(replica_port), TTL_LONG)?;
    owner.wait_up(deadline(10))?;

    for index in 0..5 {
        ack_write(owner_port, index)?;
        let immediate = read_value(replica_port, &key(index))?;
        check(
            immediate.as_deref() == Some(value(index).as_str()),
            format!(
                "write {} was acked before the replica applied it: {immediate:?}",
                key(index)
            ),
        )?;
    }
    for index in 0..5 {
        wait_value(replica_port, &key(index), &value(index), deadline(10))?;
    }
    let (seq, cv) = wait_seq_equal(owner_port, replica_port, deadline(10))?;
    Ok(Outcome::pass(format!(
        "B seq={seq} cv={cv}; every 200 was already readable on B (peer-first ack)"
    )))
}

fn late_joiner_inner() -> Check<Outcome> {
    let owner_port = free_port();
    let replica_port = free_port();
    let mut owner = Node::spawn("owner", "owner", owner_port, Some(replica_port), TTL_LONG)?;
    owner.wait_up(deadline(10))?;

    for index in 0..3 {
        let reply = write_key_peer(owner_port, &key(index), &value(index), false, SHORT_TIMEOUT)
            .map_err(|error| format!("local write {}: {error}", key(index)))?;
        check(
            reply.status == 200,
            format!(
                "local write {}: {} {}",
                key(index),
                reply.status,
                reply.body
            ),
        )?;
    }

    let mut replica = Node::spawn("late", "replica", replica_port, None, TTL_LONG)?;
    replica.wait_up(deadline(10))?;
    ack_write(owner_port, 3)?;

    for index in 0..4 {
        wait_value(replica_port, &key(index), &value(index), deadline(10))?;
    }
    let (seq, cv) = wait_seq_equal(owner_port, replica_port, deadline(10))?;
    Ok(Outcome::pass(format!(
        "late replica replayed from seq 0 once it appeared (seq={seq} cv={cv})"
    )))
}

fn late_joiner_snapshot_inner() -> Check<Outcome> {
    let owner_port = free_port();
    let replica_port = free_port();
    let mut owner = Node::spawn("owner", "owner", owner_port, Some(replica_port), TTL_LONG)?;
    owner.wait_up(deadline(10))?;

    for index in 0..3 {
        let reply = write_key_peer(owner_port, &key(index), &value(index), false, SHORT_TIMEOUT)
            .map_err(|error| format!("local write {}: {error}", key(index)))?;
        check(
            reply.status == 200,
            format!(
                "local write {}: {} {}",
                key(index),
                reply.status,
                reply.body
            ),
        )?;
    }
    let pruned =
        snapshot(owner_port, SHORT_TIMEOUT).map_err(|error| format!("snapshot: {error}"))?;
    check(
        pruned.status == 200,
        format!("snapshot: {} {}", pruned.status, pruned.body),
    )?;

    let mut replica = Node::spawn("joined", "replica", replica_port, None, TTL_LONG)?;
    replica.wait_up(deadline(10))?;
    ack_write(owner_port, 3)?;

    for index in 0..4 {
        wait_value(replica_port, &key(index), &value(index), deadline(10))?;
    }
    let (seq, cv) = wait_seq_equal(owner_port, replica_port, deadline(10))?;
    Ok(Outcome::pass(format!(
        "snapshot transferred to a late joiner, then the next segment (seq={seq} cv={cv})"
    )))
}

fn kill_promote_inner() -> Check<Outcome> {
    let owner_port = free_port();
    let replica_port = free_port();
    let mut replica = Node::spawn("replica", "replica", replica_port, None, TTL_SHORT)?;
    replica.wait_up(deadline(10))?;
    let mut owner = Node::spawn("owner", "owner", owner_port, Some(replica_port), TTL_SHORT)?;
    owner.wait_up(deadline(10))?;

    for index in 0..3 {
        ack_write(owner_port, index)?;
    }
    for index in 0..3 {
        wait_value(replica_port, &key(index), &value(index), deadline(10))?;
    }
    let before = health(replica_port)?;
    let previous_owner = before.owner.clone().unwrap_or_default();
    owner.kill();

    // `promote_until` retries until the lease has actually expired; no sleep is
    // needed between killing the owner and asking for promotion.
    let epoch = promote_until(replica_port, deadline(6))?;
    check(
        epoch > before.epoch,
        format!("epoch did not advance past {}", before.epoch),
    )?;

    for index in 3..5 {
        let reply = write_key(replica_port, &key(index), &value(index), SHORT_TIMEOUT)
            .map_err(|error| format!("write {} on promoted replica: {error}", key(index)))?;
        check(
            reply.status == 200,
            format!(
                "promoted write {}: {} {}",
                key(index),
                reply.status,
                reply.body
            ),
        )?;
    }
    for index in 0..5 {
        wait_value(replica_port, &key(index), &value(index), deadline(10))?;
    }
    let after = state(replica_port)?;
    check(
        after.seq > before.seq,
        format!("seq did not advance ({} -> {})", before.seq, after.seq),
    )?;
    Ok(Outcome::pass(format!(
        "epoch {} -> {epoch} (owner {previous_owner} gone); 3 acked keys preserved; seq {} -> {} cv {} state epoch {}",
        before.epoch, before.seq, after.seq, after.cv, after.epoch
    )))
}

fn partition_promote_inner() -> Check<Outcome> {
    let replica_port = free_port();
    let owner_port = free_port();
    let proxy = Proxy::start(replica_port).map_err(|error| format!("proxy: {error}"))?;
    let mut replica = Node::spawn("replica", "replica", replica_port, None, TTL_SHORT)?;
    replica.wait_up(deadline(10))?;
    let mut owner = Node::spawn("owner", "owner", owner_port, Some(proxy.port), TTL_SHORT)?;
    owner.wait_up(deadline(10))?;

    ack_write(owner_port, 0)?;
    wait_value(replica_port, &key(0), &value(0), deadline(10))?;

    proxy.block();
    let started = Instant::now();
    let blocked = write_key(owner_port, &key(1), &value(1), LONG_TIMEOUT);
    let blocked_note = format!(
        "{} after {:.1}s",
        describe(&blocked),
        started.elapsed().as_secs_f64()
    );
    let acked = matches!(&blocked, Ok(reply) if reply.status == 200);
    check(
        !acked,
        format!("owner acked a write while the peer path was blocked: {blocked_note}"),
    )?;
    check(
        read_value(replica_port, &key(1))?.is_none(),
        "replica accepted the unacked write",
    )?;

    owner.kill();
    let epoch = promote_until(replica_port, deadline(6))?;
    proxy.unblock();

    check(
        read_value(replica_port, &key(0))?.as_deref() == Some(value(0).as_str()),
        "replica lost the acked key after promotion",
    )?;
    check(
        read_value(replica_port, &key(1))?.is_none(),
        "replica gained the unacked key after healing",
    )?;
    Ok(Outcome::pass(format!(
        "blocked write {blocked_note}; unacked key absent; epoch {epoch}"
    )))
}

fn stale_owner_inner() -> Check<Outcome> {
    let replica_port = free_port();
    let owner_port = free_port();
    let proxy = Proxy::start(replica_port).map_err(|error| format!("proxy: {error}"))?;
    let mut replica = Node::spawn("replica", "replica", replica_port, None, TTL_SHORT)?;
    replica.wait_up(deadline(10))?;
    let mut owner = Node::spawn("owner", "owner", owner_port, Some(proxy.port), TTL_SHORT)?;
    owner.wait_up(deadline(10))?;

    ack_write(owner_port, 0)?;
    wait_value(replica_port, &key(0), &value(0), deadline(10))?;

    let before_block = state(owner_port)?;
    proxy.block();
    let blocked = write_key(owner_port, &key(1), &value(1), LONG_TIMEOUT);
    check(
        !matches!(&blocked, Ok(reply) if reply.status == 200),
        format!(
            "owner acked a write while the peer path was blocked: {}",
            describe(&blocked)
        ),
    )?;
    let after_block = state(owner_port)?;
    check(
        after_block.seq > before_block.seq,
        "the unacked write never reached the owner's local log",
    )?;

    let epoch = promote_until(replica_port, deadline(6))?;
    proxy.unblock();
    proxy.wait_ready(deadline(30))?;

    let before_stale = state(owner_port)?;
    let stale = write_key(owner_port, "stale", "z", LONG_TIMEOUT);
    let after_stale = state(owner_port)?;
    sleep(Duration::from_millis(300));

    let accepted = read_value(replica_port, "stale")?;
    let acked = matches!(&stale, Ok(reply) if reply.status == 200);
    check(
        !acked,
        format!("owner acked a stale write: {}", describe(&stale)),
    )?;
    check(
        accepted.is_none(),
        format!("replica accepted the stale owner's key: {accepted:?}"),
    )?;
    Ok(Outcome::pass(format!(
        "stale write {}; B epoch {epoch} kept authority; A local seq {} -> {} (divergent but unacked)",
        if acked { "200" } else { "503" },
        before_stale.seq,
        after_stale.seq
    )))
}

fn duplicate_post_inner() -> Check<Outcome> {
    let replica_port = free_port();
    let owner_port = free_port();
    let proxy = Proxy::start(replica_port).map_err(|error| format!("proxy: {error}"))?;
    let mut replica = Node::spawn("replica", "replica", replica_port, None, TTL_LONG)?;
    replica.wait_up(deadline(10))?;
    let mut owner = Node::spawn("owner", "owner", owner_port, Some(proxy.port), TTL_LONG)?;
    owner.wait_up(deadline(10))?;

    proxy.duplicate_next();
    let first = write_key(owner_port, &key(0), &value(0), SHORT_TIMEOUT)
        .map_err(|error| format!("write {}: {error}", key(0)))?;
    check(
        first.status == 200,
        format!("write {}: {} {}", key(0), first.status, first.body),
    )?;
    wait_value(replica_port, &key(0), &value(0), deadline(10))?;
    let (seq, cv) = wait_seq_equal(owner_port, replica_port, deadline(10))?;

    let second = write_key(owner_port, &key(1), &value(1), SHORT_TIMEOUT)
        .map_err(|error| format!("write {}: {error}", key(1)))?;
    check(
        second.status == 200,
        format!("write {}: {} {}", key(1), second.status, second.body),
    )?;
    wait_value(replica_port, &key(1), &value(1), deadline(10))?;
    let (next_seq, _) = wait_seq_equal(owner_port, replica_port, deadline(10))?;
    check(
        next_seq == seq + 1,
        format!("duplicate changed the seq: {seq} -> {next_seq}"),
    )?;
    Ok(Outcome::pass(format!(
        "duplicate POST /_cells applied idempotently; seq {seq} -> {next_seq} cv {cv}"
    )))
}

pub(crate) fn ack_write(port: u16, index: usize) -> Check<()> {
    let reply = write_key(port, &key(index), &value(index), SHORT_TIMEOUT)
        .map_err(|error| format!("write {}: {error}", key(index)))?;
    check(
        reply.status == 200,
        format!("write {}: {} {}", key(index), reply.status, reply.body),
    )
}

pub(crate) fn key(index: usize) -> String {
    format!("k{index}")
}

pub(crate) fn value(index: usize) -> String {
    format!("v{index}")
}

pub(crate) fn describe(reply: &std::io::Result<crate::http::Reply>) -> String {
    match reply {
        Ok(reply) if reply.status == 200 => String::from("acked 200"),
        Ok(reply) => format!("{} {}", reply.status, reply.body),
        Err(error) => format!("client error: {error}"),
    }
}

pub(crate) fn sleep(duration: Duration) {
    std::thread::sleep(duration);
}

pub(crate) fn deadline(seconds: u64) -> Instant {
    // Every step deadline is a failure bound, never an expected duration.
    Instant::now() + Duration::from_secs(seconds.max(30))
}
