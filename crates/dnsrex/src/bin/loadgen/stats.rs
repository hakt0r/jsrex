const DIRECT: usize = 1024;
const SUB: usize = 64;
const OCTAVES: usize = 24;
const BUCKETS: usize = DIRECT + SUB * OCTAVES;

pub const RCODE_NAMES: [&str; 16] = [
    "NOERROR", "FORMERR", "SERVFAIL", "NXDOMAIN", "NOTIMP", "REFUSED", "YXDOMAIN",
    "YXRRSET", "NXRRSET", "NOTAUTH", "NOTZONE", "RCODE11", "RCODE12", "RCODE13",
    "RCODE14", "RCODE15",
];

pub const MALFORMED_KINDS: usize = 6;
pub const MALFORMED_NAMES: [&str; MALFORMED_KINDS] = [
    "random-bytes",
    "truncated-header",
    "truncated-name",
    "bad-pointer",
    "label-over-63",
    "oversized",
];

pub struct Histogram {
    buckets: Vec<u64>,
    count: u64,
    sum: u64,
    max: u64,
}

impl Default for Histogram {
    fn default() -> Self {
        Self {
            buckets: vec![0; BUCKETS],
            count: 0,
            sum: 0,
            max: 0,
        }
    }
}

impl Histogram {
    pub fn record(&mut self, micros: u64) {
        self.buckets[bucket_index(micros)] += 1;
        self.count += 1;
        self.sum += micros;
        self.max = self.max.max(micros);
    }

    pub fn merge(&mut self, other: &Histogram) {
        for (target, value) in self.buckets.iter_mut().zip(&other.buckets) {
            *target += value;
        }
        self.count += other.count;
        self.sum += other.sum;
        self.max = self.max.max(other.max);
    }

    pub fn max(&self) -> u64 {
        self.max
    }

    pub fn mean(&self) -> u64 {
        if self.count == 0 {
            0
        } else {
            self.sum / self.count
        }
    }

    pub fn percentile(&self, fraction: f64) -> u64 {
        if self.count == 0 {
            return 0;
        }
        let target = ((self.count as f64) * fraction).ceil().max(1.0) as u64;
        let mut seen = 0;
        for (index, value) in self.buckets.iter().enumerate() {
            seen += value;
            if seen >= target {
                return bucket_value(index);
            }
        }
        self.max
    }
}

fn bucket_index(micros: u64) -> usize {
    if micros < DIRECT as u64 {
        return micros as usize;
    }
    let exponent = 63 - micros.leading_zeros() as usize;
    let sub = ((micros >> (exponent - 6)) & (SUB as u64 - 1)) as usize;
    let octave = (exponent - 10).min(OCTAVES - 1);
    (DIRECT + octave * SUB + sub).min(BUCKETS - 1)
}

fn bucket_value(index: usize) -> u64 {
    if index < DIRECT {
        return index as u64;
    }
    let rest = index - DIRECT;
    let octave = rest / SUB;
    let sub = rest % SUB;
    let exponent = 10 + octave;
    let low = ((SUB + sub) as u64) << (exponent - 6);
    low + (1 << (exponent - 7))
}

#[derive(Default)]
pub struct Worker {
    pub sent: u64,
    pub received: u64,
    pub timeouts: u64,
    pub mismatched: u64,
    pub short_reads: u64,
    pub errors: u64,
    pub truncated: u64,
    pub rcodes: [u64; 16],
    pub connections: u64,
    pub connect_failures: u64,
    pub resets: u64,
    pub histogram: Histogram,
}

impl Worker {
    pub fn record_latency(&mut self, micros: u64) {
        self.histogram.record(micros);
    }

    pub fn merge(&mut self, other: &Worker) {
        self.sent += other.sent;
        self.received += other.received;
        self.timeouts += other.timeouts;
        self.mismatched += other.mismatched;
        self.short_reads += other.short_reads;
        self.errors += other.errors;
        self.truncated += other.truncated;
        for (target, value) in self.rcodes.iter_mut().zip(&other.rcodes) {
            *target += value;
        }
        self.connections += other.connections;
        self.connect_failures += other.connect_failures;
        self.resets += other.resets;
        self.histogram.merge(&other.histogram);
    }

    pub fn latency(&self) -> Latency {
        Latency {
            p50: self.histogram.percentile(0.50),
            p90: self.histogram.percentile(0.90),
            p99: self.histogram.percentile(0.99),
            p999: self.histogram.percentile(0.999),
            max: self.histogram.max(),
            mean: self.histogram.mean(),
        }
    }
}

pub struct Latency {
    pub p50: u64,
    pub p90: u64,
    pub p99: u64,
    pub p999: u64,
    pub max: u64,
    pub mean: u64,
}

#[derive(Default)]
pub struct Malformed {
    pub sent: u64,
    pub replies: u64,
    pub short_replies: u64,
    pub errors: u64,
    pub kinds: [u64; MALFORMED_KINDS],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_buckets_keep_microsecond_precision() {
        let mut histogram = Histogram::default();
        for micros in 1..=1000 {
            histogram.record(micros);
        }
        assert_eq!(histogram.percentile(0.50), 500);
        assert_eq!(histogram.percentile(0.90), 900);
        assert_eq!(histogram.percentile(0.99), 990);
        assert_eq!(histogram.percentile(0.999), 999);
        assert_eq!(histogram.max(), 1000);
        assert_eq!(histogram.mean(), 500);
    }

    #[test]
    fn log_buckets_stay_within_one_percent() {
        let mut histogram = Histogram::default();
        histogram.record(1_000_000);
        let estimate = histogram.percentile(0.50);
        assert!(estimate.abs_diff(1_000_000) < 10_000);
    }
}
