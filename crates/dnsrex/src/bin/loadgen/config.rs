use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

pub const HELP: &str = "\
loadgen — DNS load and malformed-traffic generator for dnsrex

usage: loadgen --addr 127.0.0.1:5353 --qps 20000 --duration 30s --workers 8
               [--tcp] [--edns 1232] [--name www.hazel.example]
               [--type A|AAAA|MX|TXT|ANY|random] [--mix nxdomain[=PCT]]
               [--malformed] [--malformed-qps N] [--pid PID]
               [--inflight N] [--tcp-pipeline N] [--tcp-connections N]
               [--timeout-ms N] [--json OUT] [--quiet]

  --inflight N      keep N queries outstanding per worker (UDP, ignores --qps)
  --tcp-pipeline N  keep N queries in flight per TCP connection
  --tcp-connections N  total TCP connections (default: one per worker)
  --mix nxdomain    send PCT% (default 10) of queries as NXDOMAIN/NODATA

TCP modes run unpaced; --qps applies to UDP pacing only.
";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TypeChoice {
    Fixed(u16),
    Random,
}

impl TypeChoice {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Fixed(1) => "A",
            Self::Fixed(28) => "AAAA",
            Self::Fixed(15) => "MX",
            Self::Fixed(16) => "TXT",
            Self::Fixed(255) => "ANY",
            Self::Fixed(_) => "other",
            Self::Random => "random",
        }
    }
}

#[derive(Clone)]
pub struct Config {
    pub addr: SocketAddr,
    pub qps: u64,
    pub duration: Duration,
    pub workers: usize,
    pub tcp: bool,
    pub edns: Option<u16>,
    pub name: String,
    pub qtype: TypeChoice,
    pub mix_pct: u32,
    pub malformed: bool,
    pub malformed_qps: u64,
    pub pid: Option<u32>,
    pub json: Option<PathBuf>,
    pub quiet: bool,
    pub inflight: Option<usize>,
    pub tcp_pipeline: usize,
    pub tcp_connections: Option<u64>,
    pub timeout: Duration,
    pub seed: u64,
    pub help: bool,
}

impl Config {
    pub fn parse(args: &[String]) -> io::Result<Self> {
        let mut config = Self::default();
        let mut at = 0;
        while at < args.len() {
            let flag = args[at].as_str();
            match flag {
                "--help" | "-h" => config.help = true,
                "--addr" => config.addr = parse_addr(value(args, &mut at)?)?,
                "--qps" => config.qps = parse_number(value(args, &mut at)?)?,
                "--duration" => config.duration = parse_duration(value(args, &mut at)?)?,
                "--workers" => config.workers = parse_number(value(args, &mut at)?)?,
                "--tcp" => config.tcp = true,
                "--edns" => config.edns = Some(parse_number(value(args, &mut at)?)?),
                "--name" => config.name = value(args, &mut at)?.to_string(),
                "--type" => config.qtype = parse_type(value(args, &mut at)?)?,
                "--mix" => config.mix_pct = parse_mix(value(args, &mut at)?)?,
                "--malformed" => config.malformed = true,
                "--malformed-qps" => {
                    config.malformed_qps = parse_number(value(args, &mut at)?)?
                }
                "--pid" => config.pid = Some(parse_number(value(args, &mut at)?)?),
                "--json" => config.json = Some(PathBuf::from(value(args, &mut at)?)),
                "--quiet" => config.quiet = true,
                "--inflight" => config.inflight = Some(parse_number(value(args, &mut at)?)?),
                "--tcp-pipeline" => {
                    config.tcp_pipeline = parse_number(value(args, &mut at)?)?
                }
                "--tcp-connections" => {
                    config.tcp_connections = Some(parse_number(value(args, &mut at)?)?)
                }
                "--timeout-ms" => {
                    config.timeout = Duration::from_millis(parse_number(value(args, &mut at)?)?)
                }
                other => return Err(invalid(format!("unknown option {other}"))),
            }
            at += 1;
        }
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> io::Result<()> {
        if self.help {
            return Ok(());
        }
        if self.workers == 0 {
            return Err(invalid("--workers must be at least 1"));
        }
        if self.qps == 0 && self.inflight.is_none() {
            return Err(invalid("--qps must be at least 1"));
        }
        if self.inflight == Some(0) {
            return Err(invalid("--inflight must be at least 1"));
        }
        if self.inflight.is_some() && self.tcp {
            return Err(invalid("--inflight is a UDP mode; it cannot be combined with --tcp"));
        }
        if self.tcp_pipeline > 0 && !self.tcp {
            return Err(invalid("--tcp-pipeline requires --tcp"));
        }
        if self.tcp_connections == Some(0) {
            return Err(invalid("--tcp-connections must be at least 1"));
        }
        if self.duration.is_zero() {
            return Err(invalid("--duration must be positive"));
        }
        if self.malformed && self.malformed_qps == 0 {
            return Err(invalid("--malformed-qps must be at least 1"));
        }
        Ok(())
    }

    pub fn mode(&self) -> &'static str {
        if !self.tcp {
            "udp"
        } else if self.tcp_pipeline > 0 {
            "tcp-pipeline"
        } else {
            "tcp"
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            addr: SocketAddr::from(([127, 0, 0, 1], 5353)),
            qps: 1000,
            duration: Duration::from_secs(10),
            workers: 1,
            tcp: false,
            edns: None,
            name: "www.hazel.example".into(),
            qtype: TypeChoice::Fixed(1),
            mix_pct: 0,
            malformed: false,
            malformed_qps: 2000,
            pid: None,
            json: None,
            quiet: false,
            inflight: None,
            tcp_pipeline: 0,
            tcp_connections: None,
            timeout: Duration::from_millis(1000),
            seed: seed(),
            help: false,
        }
    }
}

fn value<'a>(args: &'a [String], at: &mut usize) -> io::Result<&'a str> {
    *at += 1;
    args.get(*at)
        .map(String::as_str)
        .ok_or_else(|| invalid("missing option value"))
}

fn parse_addr(text: &str) -> io::Result<SocketAddr> {
    text.parse()
        .map_err(|_| invalid(format!("invalid address {text}")))
}

fn parse_number<T: std::str::FromStr>(text: &str) -> io::Result<T> {
    text.parse()
        .map_err(|_| invalid(format!("invalid number {text}")))
}

fn parse_duration(text: &str) -> io::Result<Duration> {
    let (digits, scale) = if let Some(rest) = text.strip_suffix("ms") {
        (rest, 1)
    } else if let Some(rest) = text.strip_suffix('s') {
        (rest, 1000)
    } else if let Some(rest) = text.strip_suffix('m') {
        (rest, 60_000)
    } else {
        (text, 1000)
    };
    let amount: u64 = parse_number(digits)?;
    Ok(Duration::from_millis(
        amount
            .checked_mul(scale)
            .ok_or_else(|| invalid("duration is too large"))?,
    ))
}

fn parse_type(text: &str) -> io::Result<TypeChoice> {
    let choice = match text.to_ascii_uppercase().as_str() {
        "A" => TypeChoice::Fixed(1),
        "AAAA" => TypeChoice::Fixed(28),
        "MX" => TypeChoice::Fixed(15),
        "TXT" => TypeChoice::Fixed(16),
        "ANY" => TypeChoice::Fixed(255),
        "RANDOM" => TypeChoice::Random,
        other => return Err(invalid(format!("unknown qtype {other}"))),
    };
    Ok(choice)
}

fn parse_mix(text: &str) -> io::Result<u32> {
    let (kind, percent) = match text.split_once('=') {
        Some((kind, percent)) => (kind, parse_number(percent)?),
        None => (text, 10),
    };
    if kind != "nxdomain" {
        return Err(invalid(format!("unknown mix {kind}")));
    }
    if percent > 100 {
        return Err(invalid("--mix percentage must be 0..=100"));
    }
    Ok(percent)
}

fn seed() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15);
    nanos ^ ((std::process::id() as u64) << 32)
}

pub fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> io::Result<Config> {
        let args: Vec<String> = args.iter().map(|value| value.to_string()).collect();
        Config::parse(&args)
    }

    #[test]
    fn full_command_line_parses() {
        let config = parse(&[
            "--addr",
            "127.0.0.1:15353",
            "--qps",
            "20000",
            "--duration",
            "30s",
            "--workers",
            "8",
            "--edns",
            "1232",
            "--name",
            "example.com",
            "--type",
            "random",
            "--mix",
            "nxdomain=25",
            "--malformed",
            "--malformed-qps",
            "5000",
            "--pid",
            "42",
            "--json",
            "/tmp/report.json",
        ])
        .unwrap();
        assert_eq!(config.qps, 20_000);
        assert_eq!(config.duration, Duration::from_secs(30));
        assert_eq!(config.workers, 8);
        assert_eq!(config.edns, Some(1232));
        assert_eq!(config.mix_pct, 25);
        assert!(config.malformed);
        assert_eq!(config.malformed_qps, 5000);
        assert_eq!(config.pid, Some(42));
        assert_eq!(config.qtype, TypeChoice::Random);
    }

    #[test]
    fn conflicting_modes_are_rejected() {
        assert!(parse(&["--tcp", "--inflight", "4"]).is_err());
        assert!(parse(&["--tcp-pipeline", "4"]).is_err());
        assert!(parse(&["--qps", "0"]).is_err());
        assert!(parse(&["--workers", "0"]).is_err());
        assert!(parse(&["--type", "nope"]).is_err());
    }
}
