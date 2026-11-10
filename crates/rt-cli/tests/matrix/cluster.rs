//! Multi-node topologies: a three-node chain and a delayed link. These prove
//! that a replica can forward what it applies and that latency does not break
//! peer-first acknowledgement.

use crate::node::{read_value, wait_seq_equal, wait_value, Node, TTL_LONG};
use crate::proxy::Proxy;
use crate::scenarios::{ack_write, deadline, key, value};
use crate::support::{check, free_port, Check, Outcome};

pub fn chain() -> Outcome {
    chain_inner().unwrap_or_else(Outcome::fail)
}

pub fn delayed_link() -> Outcome {
    delayed_inner().unwrap_or_else(Outcome::fail)
}

fn chain_inner() -> Check<Outcome> {
    let tail_port = free_port();
    let middle_port = free_port();
    let head_port = free_port();
    let mut tail = Node::spawn("chain-tail", "replica", tail_port, None, TTL_LONG)?;
    tail.wait_up(deadline(10))?;
    let mut middle = Node::spawn(
        "chain-middle",
        "replica",
        middle_port,
        Some(tail_port),
        TTL_LONG,
    )?;
    middle.wait_up(deadline(10))?;
    let mut head = Node::spawn(
        "chain-head",
        "owner",
        head_port,
        Some(middle_port),
        TTL_LONG,
    )?;
    head.wait_up(deadline(10))?;

    for index in 0..3 {
        ack_write(head_port, index)?;
    }
    for index in 0..3 {
        wait_value(tail_port, &key(index), &value(index), deadline(15))?;
    }
    let (head_middle, _) = wait_seq_equal(head_port, middle_port, deadline(10))?;
    let (middle_tail, cv) = wait_seq_equal(middle_port, tail_port, deadline(10))?;
    Ok(Outcome::pass(format!(
        "three nodes chained head->middle->tail; every row crossed two hops (seq {head_middle}/{middle_tail}, cv {cv})"
    )))
}

fn delayed_inner() -> Check<Outcome> {
    let replica_port = free_port();
    let owner_port = free_port();
    let proxy = Proxy::start(replica_port).map_err(|error| format!("proxy: {error}"))?;
    let mut replica = Node::spawn("delay-replica", "replica", replica_port, None, TTL_LONG)?;
    replica.wait_up(deadline(10))?;
    let mut owner = Node::spawn(
        "delay-owner",
        "owner",
        owner_port,
        Some(proxy.port),
        TTL_LONG,
    )?;
    owner.wait_up(deadline(10))?;

    proxy.delay(120);
    for index in 0..3 {
        ack_write(owner_port, index)?;
        let immediate = read_value(replica_port, &key(index))?;
        check(
            immediate.as_deref() == Some(value(index).as_str()),
            format!(
                "delayed link acked {} before the replica applied it",
                key(index)
            ),
        )?;
    }
    proxy.delay(0);
    let (seq, cv) = wait_seq_equal(owner_port, replica_port, deadline(10))?;
    Ok(Outcome::pass(format!(
        "120ms per chunk in both directions; peer-first acks still waited for the replica (seq {seq} cv {cv})"
    )))
}
