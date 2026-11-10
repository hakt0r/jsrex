use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone, Copy)]
pub enum Metric {
    Rss,
    Threads,
    Fds,
}

#[derive(Clone)]
pub struct Sample {
    pub at: f64,
    pub rss_kb: Option<u64>,
    pub threads: Option<u64>,
    pub fds: Option<u64>,
}

#[derive(Default, Clone)]
pub struct Samples {
    pub points: Vec<Sample>,
}

pub struct Series {
    pub first: Option<u64>,
    pub last: Option<u64>,
    pub min: Option<u64>,
    pub max: Option<u64>,
    pub slope: f64,
}

impl Samples {
    pub fn series(&self, metric: Metric) -> Series {
        let values: Vec<(f64, u64)> = self
            .points
            .iter()
            .filter_map(|point| metric_value(point, metric).map(|value| (point.at, value)))
            .collect();
        let first = values.first().map(|(_, value)| *value);
        let last = values.last().map(|(_, value)| *value);
        let min = values.iter().map(|(_, value)| *value).min();
        let max = values.iter().map(|(_, value)| *value).max();
        Series {
            first,
            last,
            min,
            max,
            slope: slope(&values),
        }
    }
}

fn metric_value(point: &Sample, metric: Metric) -> Option<u64> {
    match metric {
        Metric::Rss => point.rss_kb,
        Metric::Threads => point.threads,
        Metric::Fds => point.fds,
    }
}

fn slope(values: &[(f64, u64)]) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let count = values.len() as f64;
    let mean_x = values.iter().map(|(x, _)| x).sum::<f64>() / count;
    let mean_y = values.iter().map(|(_, y)| *y as f64).sum::<f64>() / count;
    let mut covariance = 0.0;
    let mut variance = 0.0;
    for (x, y) in values {
        covariance += (x - mean_x) * (*y as f64 - mean_y);
        variance += (x - mean_x) * (x - mean_x);
    }
    if variance == 0.0 {
        0.0
    } else {
        covariance / variance
    }
}

pub fn spawn(pid: u32, stop: Arc<AtomicBool>) -> JoinHandle<Samples> {
    thread::spawn(move || {
        let start = Instant::now();
        let mut samples = Samples::default();
        loop {
            samples.points.push(sample(pid, start.elapsed().as_secs_f64()));
            if stop.load(Ordering::Relaxed) {
                break;
            }
            thread::sleep(INTERVAL);
        }
        samples
    })
}

fn sample(pid: u32, at: f64) -> Sample {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok();
    Sample {
        at,
        rss_kb: status.as_deref().and_then(|text| field(text, "VmRSS:")),
        threads: status.as_deref().and_then(|text| field(text, "Threads:")),
        fds: fs::read_dir(format!("/proc/{pid}/fd"))
            .ok()
            .map(|entries| entries.count() as u64),
    }
}

fn field(status: &str, key: &str) -> Option<u64> {
    let line = status.lines().find(|line| line.starts_with(key))?;
    line[key.len()..].split_whitespace().next()?.parse().ok()
}
