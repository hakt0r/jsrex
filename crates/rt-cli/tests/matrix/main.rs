//! The cell matrix: real multi-process replication, late join, failover and
//! partition behavior, printed as one readable table.
//!
//! Run with:
//!
//! ```sh
//! cargo test -p rt-cli --test matrix -- --nocapture --test-threads=1
//! ```
//!
//! Each scenario owns unique loopback ports and a unique state directory, so a
//! small worker pool runs them concurrently. Every child process is killed and
//! its state directory removed on drop; every wait is bounded.

mod cluster;
mod disaster;
mod http;
mod node;
mod proxy;
mod rejoin;
mod scale;
mod scenarios;
mod sql;
mod support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use crate::support::{Outcome, Status};

/// Each scenario drives several `jsrex` processes, so the pool is far smaller
/// than the core count: oversubscribing the machine makes the bounded waits
/// expire and the matrix flake instead of run faster.
const WORKERS: usize = 4;

type Scenario = (&'static str, usize, fn() -> Outcome);
type Row = (&'static str, usize, Outcome);

#[test]
fn cell_matrix() {
    let started = Instant::now();
    let scenarios: Vec<Scenario> = vec![
        ("replicate", 2, scenarios::replicate),
        ("late-joiner", 2, scenarios::late_joiner),
        ("late-joiner-snapshot", 2, scenarios::late_joiner_snapshot),
        ("kill-promote", 2, scenarios::kill_promote),
        ("partition-promote", 2, scenarios::partition_promote),
        ("stale-owner", 2, scenarios::stale_owner),
        ("duplicate-post", 2, scenarios::duplicate_post),
        ("stale-owner-rejoin", 2, rejoin::rejoin),
        ("sql-replicate", 2, sql::replicate),
        ("chain", 3, cluster::chain),
        ("delayed-link", 2, cluster::delayed_link),
        ("frozen-owner-resume", 2, disaster::frozen_owner_resumes),
        ("shared-directory", 2, disaster::shared_directory),
        ("upstream-partition", 2, disaster::upstream_partition),
        ("fan-out", 4, scale::fan_out),
        ("chain-5", 5, scale::chain_five),
        ("swarm-16", 16, scale::swarm),
        ("sql-fan-out", 3, scale::sql_fan_out),
    ];
    let rows = run_scenarios(&scenarios);

    println!();
    println!(
        "{:<20} {:<6} {:<11} {}",
        "scenario", "nodes", "result", "notes"
    );
    for (name, nodes, outcome) in &rows {
        println!(
            "{:<20} {:<6} {:<11} {}",
            name,
            nodes,
            outcome.status.label(),
            outcome.notes
        );
    }
    let failures = rows
        .iter()
        .filter(|(_, _, outcome)| outcome.status == Status::Fail)
        .count();
    println!("\nwall time: {:.1}s", started.elapsed().as_secs_f64());

    assert_eq!(failures, 0, "{failures} scenario(s) failed");
}

fn run_scenarios(scenarios: &[Scenario]) -> Vec<Row> {
    let next = AtomicUsize::new(0);
    let rows: Mutex<Vec<Option<Row>>> = Mutex::new((0..scenarios.len()).map(|_| None).collect());
    let workers = WORKERS.min(scenarios.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some((name, nodes, run)) = scenarios.get(index).copied() else {
                    return;
                };
                let outcome = run();
                if let Ok(mut rows) = rows.lock() {
                    rows[index] = Some((name, nodes, outcome));
                }
            });
        }
    });
    rows.into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .into_iter()
        .flatten()
        .collect()
}
