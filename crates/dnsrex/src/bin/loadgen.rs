#[path = "loadgen/config.rs"]
mod config;
#[path = "loadgen/malformed.rs"]
mod malformed;
#[path = "loadgen/query.rs"]
mod query;
#[path = "loadgen/report.rs"]
mod report;
#[path = "loadgen/resources.rs"]
mod resources;
#[path = "loadgen/stats.rs"]
mod stats;
#[path = "loadgen/tcp.rs"]
mod tcp;
#[path = "loadgen/udp.rs"]
mod udp;

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Instant;

use config::Config;
use query::Templates;
use stats::{Malformed, Worker};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match Config::parse(&args).and_then(run) {
        Ok(()) => {}
        Err(error) => {
            eprintln!("loadgen: {error}");
            std::process::exit(2);
        }
    }
}

fn run(config: Config) -> std::io::Result<()> {
    if config.help {
        println!("{}", config::HELP);
        return Ok(());
    }
    let templates = Arc::new(Templates::new(&config)?);
    let barrier = Arc::new(Barrier::new(
        config.workers + 1 + usize::from(config.malformed),
    ));
    let stop = Arc::new(AtomicBool::new(false));
    let samples = config
        .pid
        .map(|pid| resources::spawn(pid, Arc::clone(&stop)));
    let connections = Arc::new(std::sync::atomic::AtomicU64::new(0));

    let udp = spawn_udp(&config, &templates, &barrier);
    let tcp = spawn_tcp(&config, &templates, &barrier, &connections);
    let malformed = spawn_malformed(&config, &barrier);

    let started = Instant::now();
    barrier.wait();
    let workers = join(udp, tcp);
    let wall = started.elapsed();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let samples = samples.map(join_samples);
    let malformed = malformed.map(join_malformed);

    let totals = workers
        .iter()
        .fold(Worker::default(), |mut total, worker| {
            total.merge(worker);
            total
        });
    let report = report::Report {
        config: &config,
        totals,
        wall,
        samples,
        malformed,
    };
    report.emit()
}

fn spawn_udp(
    config: &Config,
    templates: &Arc<Templates>,
    barrier: &Arc<Barrier>,
) -> Vec<thread::JoinHandle<Worker>> {
    if config.tcp {
        return Vec::new();
    }
    (0..config.workers)
        .map(|index| udp::spawn(config.clone(), Arc::clone(templates), Arc::clone(barrier), index))
        .collect()
}

fn spawn_tcp(
    config: &Config,
    templates: &Arc<Templates>,
    barrier: &Arc<Barrier>,
    connections: &Arc<std::sync::atomic::AtomicU64>,
) -> Vec<thread::JoinHandle<Worker>> {
    if !config.tcp {
        return Vec::new();
    }
    (0..config.workers)
        .map(|index| {
            tcp::spawn(
                config.clone(),
                Arc::clone(templates),
                Arc::clone(barrier),
                index,
                Arc::clone(connections),
            )
        })
        .collect()
}

fn spawn_malformed(config: &Config, barrier: &Arc<Barrier>) -> Option<thread::JoinHandle<Malformed>> {
    if !config.malformed {
        return None;
    }
    Some(malformed::spawn(config.clone(), Arc::clone(barrier)))
}

fn join(
    udp: Vec<thread::JoinHandle<Worker>>,
    tcp: Vec<thread::JoinHandle<Worker>>,
) -> Vec<Worker> {
    udp.into_iter()
        .chain(tcp)
        .filter_map(|handle| handle.join().ok())
        .collect()
}

fn join_samples(handle: thread::JoinHandle<resources::Samples>) -> resources::Samples {
    handle.join().unwrap_or_default()
}

fn join_malformed(handle: thread::JoinHandle<Malformed>) -> Malformed {
    handle.join().unwrap_or_default()
}
