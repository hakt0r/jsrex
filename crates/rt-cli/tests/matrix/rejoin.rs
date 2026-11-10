//! A partitioned owner that lost the lease rejoins through quarantine: it drops
//! its unacked local log, adopts the peer's snapshot and never writes again.

use std::time::Duration;

use crate::node::{
    health, promote_until, read_value, resync, state, wait_value, write_key, Node, TTL_SHORT,
};
use crate::proxy::Proxy;
use crate::scenarios::{ack_write, deadline, key, value};
use crate::support::{check, free_port, Check, Outcome};

const LONG_TIMEOUT: Duration = Duration::from_secs(30);

pub fn rejoin() -> Outcome {
    rejoin_inner().unwrap_or_else(Outcome::fail)
}

fn rejoin_inner() -> Check<Outcome> {
    let replica_port = free_port();
    let owner_port = free_port();
    let proxy = Proxy::start(replica_port).map_err(|error| format!("proxy: {error}"))?;
    let mut replica = Node::spawn("replica", "replica", replica_port, None, TTL_SHORT)?;
    replica.wait_up(deadline(10))?;
    let mut owner = Node::spawn("owner", "owner", owner_port, Some(proxy.port), TTL_SHORT)?;
    owner.wait_up(deadline(10))?;

    ack_write(owner_port, 0)?;
    crate::node::wait_value(replica_port, &key(0), &value(0), deadline(10))?;

    proxy.block();
    let blocked = write_key(owner_port, &key(1), &value(1), LONG_TIMEOUT);
    check(
        !matches!(&blocked, Ok(reply) if reply.status == 200),
        "the owner acked a write while the peer path was blocked",
    )?;

    let epoch = promote_until(replica_port, deadline(6))?;
    proxy.unblock();
    proxy.wait_ready(deadline(30))?;

    let divergent = write_key(owner_port, "stale", "z", LONG_TIMEOUT);
    check(
        !matches!(&divergent, Ok(reply) if reply.status == 200),
        "the stale owner acked a write after losing the lease",
    )?;

    let before = state(owner_port)?;
    let reply = resync(owner_port, LONG_TIMEOUT).map_err(|error| format!("resync: {error}"))?;
    check(
        reply.status == 200,
        format!("resync: {} {}", reply.status, reply.body),
    )?;
    let after = state(owner_port)?;
    check(
        after.seq < before.seq,
        format!(
            "resync did not discard the divergent log ({} -> {})",
            before.seq, after.seq
        ),
    )?;
    check(
        after.epoch == epoch,
        format!(
            "resync adopted epoch {} but the peer holds {epoch}",
            after.epoch
        ),
    )?;
    let peer = state(replica_port)?;
    check(
        after.seq <= peer.seq,
        format!(
            "resync left owner seq {} above peer seq {}",
            after.seq, peer.seq
        ),
    )?;

    wait_value(owner_port, &key(0), &value(0), deadline(30))?;
    let rejoined = state(owner_port)?;
    let (seq, cv) = (rejoined.seq, rejoined.cv);
    for key in [key(1), String::from("stale")] {
        let value = read_value(owner_port, &key)?;
        check(
            value.is_none(),
            format!("the rejoined owner kept {key}={value:?}"),
        )?;
    }
    let resumed = health(owner_port)?;
    check(
        resumed.quarantined.is_none(),
        format!("the cell is still quarantined ({:?})", resumed.quarantined),
    )?;
    let denied = write_key(owner_port, "after-resync", "z", LONG_TIMEOUT);
    check(
        !matches!(&denied, Ok(reply) if reply.status == 200),
        "the resynced stale owner acked a write",
    )?;
    Ok(Outcome::pass(format!(
        "divergent log {} -> {} discarded; epoch {epoch} adopted; converged at seq {seq} cv {cv}; writes still refused",
        before.seq, after.seq
    )))
}
