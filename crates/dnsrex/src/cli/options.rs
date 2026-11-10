use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;

pub const DEFAULT_STATE: &str = "dnsrex-state";
pub const DEFAULT_CELL: &str = "dns/prod";

pub struct Options {
    pub state: PathBuf,
    pub class: String,
    pub id: String,
    pub data: Option<PathBuf>,
    pub listen: Vec<SocketAddr>,
    pub tcp: bool,
    pub push_to: Vec<String>,
    pub accept: Option<SocketAddr>,
    pub token: Option<String>,
    pub owner: String,
    pub server: Option<String>,
    pub if_seq: u64,
    pub from: u64,
    pub out: Option<PathBuf>,
    pub snapshot: bool,
    pub json: bool,
}

impl Options {
    pub fn parse(args: &[String]) -> io::Result<Self> {
        let mut options = Self {
            state: PathBuf::from(DEFAULT_STATE),
            class: "dns".into(),
            id: "prod".into(),
            data: None,
            listen: Vec::new(),
            tcp: true,
            push_to: Vec::new(),
            accept: None,
            token: None,
            owner: default_owner(),
            server: None,
            if_seq: 0,
            from: 0,
            out: None,
            snapshot: false,
            json: false,
        };
        let mut at = 0;
        while at < args.len() {
            let flag = args[at].as_str();
            match flag {
                "--state" => options.state = PathBuf::from(value(args, &mut at)?),
                "--cell" => {
                    let cell = value(args, &mut at)?;
                    let (class, id) = cell
                        .split_once('/')
                        .ok_or_else(|| invalid("--cell must be class/id"))?;
                    options.class = class.to_string();
                    options.id = id.to_string();
                }
                "--data" => options.data = Some(PathBuf::from(value(args, &mut at)?)),
                "--listen" => options.listen.push(parse_addr(value(args, &mut at)?)?),
                "--no-tcp" => options.tcp = false,
                "--push-to" => options.push_to.push(value(args, &mut at)?.to_string()),
                "--accept" => options.accept = Some(parse_addr(value(args, &mut at)?)?),
                "--token" => options.token = Some(value(args, &mut at)?.to_string()),
                "--token-file" => {
                    let path = value(args, &mut at)?;
                    options.token = Some(fs::read_to_string(path)?.trim().to_string());
                }
                "--owner" => options.owner = value(args, &mut at)?.to_string(),
                "--server" => options.server = Some(value(args, &mut at)?.to_string()),
                "--if-seq" => options.if_seq = parse_seq(value(args, &mut at)?)?,
                "--from" => options.from = parse_seq(value(args, &mut at)?)?,
                "--out" => options.out = Some(PathBuf::from(value(args, &mut at)?)),
                "--snapshot" => options.snapshot = true,
                "--json" => options.json = true,
                other => return Err(invalid(format!("unknown option {other}"))),
            }
            at += 1;
        }
        if options.listen.is_empty() {
            options.listen.push("127.0.0.1:5353".parse().map_err(|_| invalid("bad default address"))?);
            options.listen.push("[::1]:5353".parse().map_err(|_| invalid("bad default address"))?);
        }
        if options.accept.is_some() && options.token.is_none() {
            return Err(invalid("--accept requires --token or --token-file"));
        }
        if !options.push_to.is_empty() && options.token.is_none() {
            return Err(invalid("--push-to requires --token or --token-file"));
        }
        if options.server.is_some() && options.token.is_none() {
            return Err(invalid("--server requires --token or --token-file"));
        }
        Ok(options)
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

fn parse_seq(text: &str) -> io::Result<u64> {
    text.parse()
        .map_err(|_| invalid(format!("invalid --if-seq {text}")))
}

fn default_owner() -> String {
    let host = std::env::var("HOSTNAME")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| fs::read_to_string("/etc/hostname").ok())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "dnsrex".into());
    format!("dnsrex@{host}")
}

pub fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}
