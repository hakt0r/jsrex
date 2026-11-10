use std::fs;
use std::io;
use std::time::Duration;

use crate::config::Config;
use crate::resources::{Metric, Samples, Series};
use crate::stats::{Malformed, Worker, MALFORMED_NAMES, RCODE_NAMES};

pub struct Report<'a> {
    pub config: &'a Config,
    pub totals: Worker,
    pub wall: Duration,
    pub samples: Option<Samples>,
    pub malformed: Option<Malformed>,
}

impl Report<'_> {
    pub fn emit(&self) -> io::Result<()> {
        if let Some(path) = &self.config.json {
            fs::write(path, self.json())?;
            return Ok(());
        }
        if !self.config.quiet {
            print!("{}", self.table());
        }
        Ok(())
    }

    fn duration(&self) -> f64 {
        self.config.duration.as_secs_f64()
    }

    fn span(&self) -> f64 {
        self.duration().min(self.wall.as_secs_f64()).max(f64::MIN_POSITIVE)
    }

    fn achieved(&self) -> f64 {
        self.totals.received as f64 / self.span()
    }

    fn loss(&self) -> f64 {
        if self.totals.sent == 0 {
            0.0
        } else {
            let missing = self.totals.sent.saturating_sub(self.totals.received);
            missing as f64 / self.totals.sent as f64 * 100.0
        }
    }

    fn json(&self) -> String {
        let latency = self.totals.latency();
        let mut out = String::new();
        out.push('{');
        out.push_str(&format!(
            "\"target\":\"{}\",\"name\":\"{}\",\"qtype\":\"{}\",\"mode\":\"{}\",\"qps_target\":{},\"duration_s\":{:.3},\"wall_s\":{:.3},",
            self.config.addr,
            self.config.name,
            self.config.qtype.label(),
            self.config.mode(),
            self.config.qps,
            self.duration(),
            self.wall.as_secs_f64()
        ));
        out.push_str(&format!(
            "\"workers\":{},\"inflight\":{},\"tcp_pipeline\":{},\"edns\":{},",
            self.config.workers,
            json_usize(self.config.inflight),
            self.config.tcp_pipeline,
            opt_u16(self.config.edns)
        ));
        out.push_str(&format!(
            "\"sent\":{},\"received\":{},\"timeouts\":{},\"mismatched_ids\":{},\"short_reads\":{},\"errors\":{},\"truncated\":{},",
            self.totals.sent,
            self.totals.received,
            self.totals.timeouts,
            self.totals.mismatched,
            self.totals.short_reads,
            self.totals.errors,
            self.totals.truncated
        ));
        out.push_str(&format!(
            "\"connections\":{},\"connect_failures\":{},\"resets\":{},\"achieved_qps\":{:.3},\"loss_pct\":{:.4},",
            self.totals.connections,
            self.totals.connect_failures,
            self.totals.resets,
            self.achieved(),
            self.loss()
        ));
        out.push_str(&format!("\"rcodes\":{},", self.rcodes_json()));
        out.push_str(&format!(
            "\"latency_us\":{{\"p50\":{},\"p90\":{},\"p99\":{},\"p99_9\":{},\"max\":{},\"mean\":{}}},",
            latency.p50, latency.p90, latency.p99, latency.p999, latency.max, latency.mean
        ));
        out.push_str(&format!("\"resources\":{},", self.resources_json()));
        out.push_str(&format!("\"malformed\":{}", self.malformed_json()));
        out.push('}');
        out
    }

    fn rcodes_json(&self) -> String {
        let items: Vec<String> = (0..16)
            .map(|index| format!("\"{}\":{}", RCODE_NAMES[index], self.totals.rcodes[index]))
            .collect();
        format!("{{{}}}", items.join(","))
    }

    fn resources_json(&self) -> String {
        let Some(samples) = &self.samples else {
            return "null".into();
        };
        format!(
            "{{\"pid\":{},\"samples\":{},\"rss_kb\":{},\"threads\":{},\"fds\":{}}}",
            self.config.pid.unwrap_or(0),
            samples.points.len(),
            series_json(&samples.series(Metric::Rss)),
            series_json(&samples.series(Metric::Threads)),
            series_json(&samples.series(Metric::Fds))
        )
    }

    fn malformed_json(&self) -> String {
        let Some(malformed) = &self.malformed else {
            return "null".into();
        };
        let kinds: Vec<String> = (0..MALFORMED_NAMES.len())
            .map(|index| format!("\"{}\":{}", MALFORMED_NAMES[index], malformed.kinds[index]))
            .collect();
        format!(
            "{{\"sent\":{},\"replies\":{},\"short_replies\":{},\"errors\":{},\"kinds\":{{{}}}}}",
            malformed.sent,
            malformed.replies,
            malformed.short_replies,
            malformed.errors,
            kinds.join(",")
        )
    }

    fn table(&self) -> String {
        let latency = self.totals.latency();
        let mut out = String::new();
        out.push_str(&format!(
            "target {}  mode {}  qps {}  duration {:.3}s  workers {}  inflight {}\n",
            self.config.addr,
            self.config.mode(),
            self.config.qps,
            self.duration(),
            self.config.workers,
            opt_usize(self.config.inflight)
        ));
        out.push_str(&format!(
            "sent {}  received {}  timeouts {}  mismatched {}  short {}  errors {}\n",
            self.totals.sent,
            self.totals.received,
            self.totals.timeouts,
            self.totals.mismatched,
            self.totals.short_reads,
            self.totals.errors
        ));
        out.push_str(&format!(
            "achieved {:.3} qps  loss {:.4}%  truncated {}  wall {:.3}s\n",
            self.achieved(),
            self.loss(),
            self.totals.truncated,
            self.wall.as_secs_f64()
        ));
        if self.totals.connections > 0 || self.config.tcp {
            out.push_str(&format!(
                "connections {}  connect_failures {}  resets {}\n",
                self.totals.connections, self.totals.connect_failures, self.totals.resets
            ));
        }
        out.push_str(&format!("rcode {}\n", self.rcodes_table()));
        out.push_str(&format!(
            "latency_us p50 {}  p90 {}  p99 {}  p99.9 {}  max {}  mean {}\n",
            latency.p50, latency.p90, latency.p99, latency.p999, latency.max, latency.mean
        ));
        if let Some(samples) = &self.samples {
            out.push_str(&format!(
                "resources pid {} samples {}\n  rss_kb {}\n  threads {}\n  fds {}\n",
                self.config.pid.unwrap_or(0),
                samples.points.len(),
                series_table(&samples.series(Metric::Rss)),
                series_table(&samples.series(Metric::Threads)),
                series_table(&samples.series(Metric::Fds))
            ));
        }
        if let Some(malformed) = &self.malformed {
            let kinds: Vec<String> = (0..MALFORMED_NAMES.len())
                .map(|index| {
                    format!("{} {}", MALFORMED_NAMES[index], malformed.kinds[index])
                })
                .collect();
            out.push_str(&format!(
                "malformed sent {}  replies {}  short {}  errors {}  {}\n",
                malformed.sent,
                malformed.replies,
                malformed.short_replies,
                malformed.errors,
                kinds.join("  ")
            ));
        }
        out
    }

    fn rcodes_table(&self) -> String {
        let total: u64 = self.totals.rcodes.iter().sum();
        let items: Vec<String> = (0..16)
            .filter(|&index| self.totals.rcodes[index] > 0)
            .map(|index| {
                let count = self.totals.rcodes[index];
                let percent = if total == 0 {
                    0.0
                } else {
                    count as f64 / total as f64 * 100.0
                };
                format!("{} {} ({:.3}%)", RCODE_NAMES[index], count, percent)
            })
            .collect();
        if items.is_empty() {
            "none".into()
        } else {
            items.join("  ")
        }
    }
}

fn series_json(series: &Series) -> String {
    format!(
        "{{\"first\":{},\"last\":{},\"min\":{},\"max\":{},\"slope\":{:.4}}}",
        opt(series.first),
        opt(series.last),
        opt(series.min),
        opt(series.max),
        series.slope
    )
}

fn series_table(series: &Series) -> String {
    format!(
        "{} -> {}  min {} max {}  slope {:+.4}/s",
        display(series.first),
        display(series.last),
        display(series.min),
        display(series.max),
        series.slope
    )
}

fn opt(value: Option<u64>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => "null".into(),
    }
}

fn display(value: Option<u64>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => "-".into(),
    }
}

fn opt_usize(value: Option<usize>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => "-".into(),
    }
}

fn json_usize(value: Option<usize>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => "null".into(),
    }
}

fn opt_u16(value: Option<u16>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => "null".into(),
    }
}
