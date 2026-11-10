//! Wider topologies: fan-out, a five-node chain, and a sixteen-node swarm. All
//! replicas link directly to the owner, so peer-first acks cover every node.

use std::time::Instant;

use crate::node::{schema, wait_seq_equal, wait_value, Node, TTL_LONG};
use crate::scenarios::{ack_write, deadline, key, value};
use crate::support::{check, free_port, Check, Outcome};

const FAN_OUT: usize = 3;
const CHAIN: usize = 5;
const SWARM: usize = 16;

pub fn fan_out() -> Outcome {
    fan_out_inner().unwrap_or_else(Outcome::fail)
}

pub fn chain_five() -> Outcome {
    chain_inner().unwrap_or_else(Outcome::fail)
}

pub fn swarm() -> Outcome {
    swarm_inner().unwrap_or_else(Outcome::fail)
}

pub fn sql_fan_out() -> Outcome {
    sql_fan_inner().unwrap_or_else(Outcome::fail)
}

fn fan_out_inner() -> Check<Outcome> {
    let owner_port = free_port();
    let replica_ports = ports(FAN_OUT);
    let replicas = spawn_replicas("fan", &replica_ports)?;
    let mut owner = Node::spawn_many("fan-owner", "owner", owner_port, &replica_ports, TTL_LONG)?;
    owner.wait_up(deadline(10))?;

    for index in 0..3 {
        ack_write(owner_port, index)?;
        for port in &replica_ports {
            wait_value(*port, &key(index), &value(index), deadline(10))?;
        }
    }
    let (seq, cv) = wait_all(owner_port, &replica_ports, deadline(15))?;
    drop(replicas);
    Ok(Outcome::pass(format!(
        "fan-out to {FAN_OUT} replicas; every acked write was readable on all of them (seq {seq} cv {cv})"
    )))
}

fn chain_inner() -> Check<Outcome> {
    let chain = ports(CHAIN);
    let mut nodes: Vec<Node> = Vec::with_capacity(CHAIN);
    for index in (0..CHAIN).rev() {
        let peers = if index + 1 < CHAIN {
            vec![chain[index + 1]]
        } else {
            Vec::new()
        };
        let role = if index == 0 { "owner" } else { "replica" };
        let name = format!("chain5-{index}");
        let mut node = Node::spawn_many(&name, role, chain[index], &peers, TTL_LONG)?;
        node.wait_up(deadline(10))?;
        nodes.push(node);
    }

    for index in 0..3 {
        ack_write(chain[0], index)?;
    }
    wait_value(chain[CHAIN - 1], &key(2), &value(2), deadline(20))?;
    let mut last = (0, 0);
    for index in 0..CHAIN - 1 {
        last = wait_seq_equal(chain[index], chain[index + 1], deadline(15))?;
    }
    Ok(Outcome::pass(format!(
        "{CHAIN}-node chain; the tail applied every row through four hops (seq {} cv {})",
        last.0, last.1
    )))
}

fn swarm_inner() -> Check<Outcome> {
    let owner_port = free_port();
    let replica_ports = ports(SWARM - 1);
    let replicas = spawn_replicas("swarm", &replica_ports)?;
    let mut owner = Node::spawn_many("swarm-owner", "owner", owner_port, &replica_ports, TTL_LONG)?;
    owner.wait_up(deadline(10))?;

    for index in 0..2 {
        ack_write(owner_port, index)?;
    }
    for index in 0..2 {
        for port in &replica_ports {
            wait_value(*port, &key(index), &value(index), deadline(20))?;
        }
    }
    let (seq, cv) = wait_all(owner_port, &replica_ports, deadline(20))?;
    drop(replicas);
    Ok(Outcome::pass(format!(
        "{SWARM} nodes converged through one owner; every ack waited for all {} replicas (seq {seq} cv {cv})",
        replica_ports.len()
    )))
}

fn sql_fan_inner() -> Check<Outcome> {
    let owner_port = free_port();
    let replica_ports = ports(2);
    let replicas = spawn_sql_replicas("sql-fan", &replica_ports)?;
    let mut owner = Node::spawn_sql_many(
        "sql-fan-owner",
        "owner",
        owner_port,
        &replica_ports,
        TTL_LONG,
    )?;
    owner.wait_up(deadline(10))?;

    for index in 0..2 {
        ack_write(owner_port, index)?;
        for port in &replica_ports {
            wait_value(*port, &key(index), &value(index), deadline(10))?;
        }
    }
    for port in &replica_ports {
        check(
            schema(*port)? == 1,
            format!("replica {port} did not apply the migration"),
        )?;
    }
    let (seq, cv) = wait_all(owner_port, &replica_ports, deadline(15))?;
    drop(replicas);
    Ok(Outcome::pass(format!(
        "SQL changesets fanned out to {} replicas, each applying the migration from the log (seq {seq} cv {cv})",
        replica_ports.len()
    )))
}

fn spawn_sql_replicas(prefix: &str, ports: &[u16]) -> Check<Vec<Node>> {
    let mut nodes = Vec::with_capacity(ports.len());
    for (index, port) in ports.iter().enumerate() {
        let name = format!("{prefix}-{index}");
        let mut node = Node::spawn_sql_many(&name, "replica", *port, &[], TTL_LONG)?;
        node.wait_up(deadline(10))?;
        nodes.push(node);
    }
    Ok(nodes)
}

fn ports(count: usize) -> Vec<u16> {
    (0..count).map(|_| free_port()).collect()
}

fn spawn_replicas(prefix: &str, ports: &[u16]) -> Check<Vec<Node>> {
    let mut nodes = Vec::with_capacity(ports.len());
    for (index, port) in ports.iter().enumerate() {
        let name = format!("{prefix}-{index}");
        let mut node = Node::spawn_many(&name, "replica", *port, &[], TTL_LONG)?;
        node.wait_up(deadline(10))?;
        nodes.push(node);
    }
    Ok(nodes)
}

fn wait_all(owner: u16, replicas: &[u16], deadline: Instant) -> Check<(u64, u64)> {
    let mut last = (0, 0);
    for port in replicas {
        last = wait_seq_equal(owner, *port, deadline)?;
    }
    Ok(last)
}
