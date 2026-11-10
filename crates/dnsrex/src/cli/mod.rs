mod options;
mod report;

use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;

use self::options::{invalid, Options, DEFAULT_CELL, DEFAULT_STATE};
use crate::cell::{self, SyncConfig};
use crate::control::client::{self, PeerError};
use crate::control::frame;
use crate::server::{self, Shared};
use crate::zone::{self, Db};

pub fn main() -> i32 {
    match run(std::env::args().skip(1).collect()) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("dnsrex: {error}");
            1
        }
    }
}

fn run(args: Vec<String>) -> io::Result<i32> {
    let Some(command) = args.first().map(String::as_str) else {
        return Err(usage());
    };
    match command {
        "serve" => {
            serve(&args[1..])?;
            Ok(0)
        }
        "publish" => publish(&args[1..]),
        "status" => status(&args[1..]),
        "zone" => zone_info(&args[1..]),
        "export" => export(&args[1..]),
        "apply" => apply(&args[1..]),
        "check" => check(&args[1..]),
        "-h" | "--help" | "help" => {
            println!("{}", help());
            Ok(0)
        }
        other => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("unknown command {other}"),
        )),
    }
}

fn serve(args: &[String]) -> io::Result<()> {
    let options = Options::parse(args)?;
    if options.data.is_some() && (!options.push_to.is_empty() || options.accept.is_some()) {
        return Err(invalid("--data cannot be combined with --push-to/--accept"));
    }
    let data = options.data.as_deref().map(fs::read_to_string).transpose()?;
    let (db, cell) = if let Some(text) = data {
        (zone::parse(&text).map_err(|e| invalid(e.to_string()))?, None)
    } else {
        let cell = cell::open(&options.state, &options.class, &options.id)?;
        let db = match cell.get(cell::KEY)? {
            Some(bytes) => cell::load(&bytes)?,
            None => Db::empty(),
        };
        (db, Some(cell))
    };
    let shared = Arc::new(Shared::new(db));
    if let Some(cell) = cell.clone() {
        shared
            .serving_seq
            .store(cell.seq(), std::sync::atomic::Ordering::SeqCst);
        cell::spawn(
            cell,
            Arc::clone(&shared),
            SyncConfig {
                peers: options.push_to.clone(),
                token: options.token.clone(),
                accept: options.accept,
            },
        )?;
    }

    let mut udp = Vec::new();
    let mut tcp = Vec::new();
    for addr in &options.listen {
        let listener = server::UdpListener::bind(*addr)?;
        eprintln!("dnsrex: udp {}", listener.local_addr());
        udp.push(listener);
        if options.tcp {
            let listener = server::bind_tcp(*addr)?;
            eprintln!("dnsrex: tcp {}", listener.local_addr()?);
            tcp.push(listener);
        }
    }

    let runtime = runtime()?;
    runtime.block_on(async move {
        let shutdown = Arc::clone(&shared);
        tokio::spawn(async move {
            wait_for_signal().await;
            shutdown.stop();
        });
        let udp = server::serve_udp(udp, Arc::clone(&shared));
        let tcp = server::serve_tcp(tcp, shared);
        tokio::try_join!(udp, tcp)?;
        Ok::<(), io::Error>(())
    })
}

fn publish(args: &[String]) -> io::Result<i32> {
    let options = Options::parse(args)?;
    let path = options
        .data
        .as_deref()
        .ok_or_else(|| invalid("publish needs --data <file>"))?;
    let text = read_data(path)?;
    let Some(server) = options.server.as_deref() else {
        return publish_local(&options, &text);
    };
    let receipt = runtime()?.block_on(client::publish(
        server,
        options.token.as_deref(),
        options.if_seq,
        &options.owner,
        &text,
    ));
    Ok(match receipt {
        Ok(ack) => report::publish_ok(options.json, ack.seq, ack.cv, ack.epoch),
        Err(error) => publish_failure(options.json, &error),
    })
}

fn publish_local(options: &Options, text: &str) -> io::Result<i32> {
    let cell = match cell::open(&options.state, &options.class, &options.id) {
        Ok(cell) => cell,
        Err(error) => return Ok(report::control_error(options.json, &error.to_string())),
    };
    let current = cell.seq();
    if options.if_seq != 0 && options.if_seq != current {
        return Ok(report::publish_conflict(options.json, current));
    }
    if let Err(error) = zone::parse(text) {
        return Ok(report::publish_invalid(
            options.json,
            error.line,
            &error.message,
        ));
    }
    match cell::publish_valid(&cell, text, &options.owner) {
        Ok(result) => Ok(report::publish_ok(
            options.json,
            result.seq,
            result.cv,
            result.epoch,
        )),
        Err(error) => Ok(report::control_error(options.json, &error.to_string())),
    }
}

fn export(args: &[String]) -> io::Result<i32> {
    let options = Options::parse(args)?;
    let server = options
        .server
        .as_deref()
        .ok_or_else(|| invalid("export needs --server <host:port>"))?;
    let out = options
        .out
        .as_deref()
        .ok_or_else(|| invalid("export needs --out <file>"))?;
    let receipt = runtime()?.block_on(client::export(server, options.token.as_deref(), options.from));
    Ok(match receipt {
        Ok(export) => match std::fs::write(out, &export.bytes) {
            Ok(()) => report::export_ok(
                options.json,
                export.seq,
                export.cv,
                export.snapshot,
                export.bytes.len(),
            ),
            Err(error) => report::control_error(options.json, &error.to_string()),
        },
        Err(error) => report::control_error(options.json, &error.to_string()),
    })
}

fn apply(args: &[String]) -> io::Result<i32> {
    let options = Options::parse(args)?;
    let server = options
        .server
        .as_deref()
        .ok_or_else(|| invalid("apply needs --server <host:port>"))?;
    let path = options
        .data
        .as_deref()
        .ok_or_else(|| invalid("apply needs --data <file>"))?;
    let bytes = std::fs::read(path)?;
    let kind = if options.snapshot {
        frame::Kind::Snapshot
    } else {
        frame::Kind::Segment
    };
    let receipt = runtime()?.block_on(client::send(server, options.token.as_deref(), kind, &bytes));
    Ok(match receipt {
        Ok(ack) => report::publish_ok(options.json, ack.seq, ack.cv, ack.epoch),
        Err(error) => report::control_error(options.json, &error.to_string()),
    })
}

fn status(args: &[String]) -> io::Result<i32> {
    let options = Options::parse(args)?;
    let server = options
        .server
        .as_deref()
        .ok_or_else(|| invalid("status needs --server <host:port>"))?;
    let receipt = runtime()?.block_on(client::status(server, options.token.as_deref()));
    Ok(match receipt {
        Ok(status) => report::status(options.json, &status),
        Err(error) => report::control_error(options.json, &error.to_string()),
    })
}

fn zone_info(args: &[String]) -> io::Result<i32> {
    let options = Options::parse(args)?;
    let server = options
        .server
        .as_deref()
        .ok_or_else(|| invalid("zone needs --server <host:port>"))?;
    let receipt = runtime()?.block_on(client::zone(server, options.token.as_deref()));
    Ok(match receipt {
        Ok(zone) => report::zone(options.json, &zone),
        Err(error) => report::control_error(options.json, &error.to_string()),
    })
}

fn check(args: &[String]) -> io::Result<i32> {
    let options = Options::parse(args)?;
    let path = options
        .data
        .as_deref()
        .ok_or_else(|| invalid("check needs --data <file>"))?;
    let text = read_data(path)?;
    let db = match zone::parse(&text) {
        Ok(db) => db,
        Err(error) => {
            return Ok(report::check_invalid(
                options.json,
                error.line,
                &error.message,
            ))
        }
    };
    Ok(report::check_ok(options.json, db.zones()))
}

fn read_data(path: &Path) -> io::Result<String> {
    if path == Path::new("-") {
        let mut text = String::new();
        io::stdin().read_to_string(&mut text)?;
        return Ok(text);
    }
    fs::read_to_string(path)
}

fn publish_failure(json: bool, error: &io::Error) -> i32 {
    match PeerError::of(error) {
        Some(peer) if peer.code == frame::CONFLICT => {
            report::publish_conflict(json, conflict_seq(&peer.message))
        }
        Some(peer) if peer.code == frame::INVALID => {
            let (line, message) = line_and_message(&peer.message);
            report::publish_invalid(json, line, &message)
        }
        _ => report::control_error(json, &error.to_string()),
    }
}

fn conflict_seq(message: &str) -> u64 {
    message
        .rsplit_once("current_seq=")
        .and_then(|(_, value)| value.trim().parse().ok())
        .unwrap_or(0)
}

fn line_and_message(text: &str) -> (usize, String) {
    let Some(rest) = text.strip_prefix("line ") else {
        return (0, text.to_string());
    };
    let Some((line, message)) = rest.split_once(':') else {
        return (0, text.to_string());
    };
    match line.trim().parse() {
        Ok(line) => (line, message.trim_start().to_string()),
        Err(_) => (0, text.to_string()),
    }
}

fn runtime() -> io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

async fn wait_for_signal() {
    let terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate());
    match terminate {
        Ok(mut terminate) => {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
        }
        Err(_) => {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}

fn usage() -> io::Error {
    invalid("usage: dnsrex <serve|publish|status|zone|check> [options]")
}

fn help() -> String {
    format!(
        "dnsrex — lean authoritative DNS with rt-cells replication\n\n\
         serve    --state DIR [--cell CLASS/ID] [--data FILE]\n\
         \x20        [--listen ADDR]... [--no-tcp]\n\
         \x20        [--push-to HOST:PORT]... [--accept ADDR]\n\
         \x20        [--token TOKEN | --token-file FILE]\n\n\
         publish  (--server HOST:PORT --token T | --state DIR) --data FILE\n\
         \x20        [--cell CLASS/ID] [--owner NAME] [--if-seq N] [--json]\n\
         export   --server HOST:PORT --token T --from N --out FILE [--json]\n\
         apply    --server HOST:PORT --token T --data FILE [--snapshot] [--json]\n\
         status   --server HOST:PORT --token T [--json]\n\
         zone     --server HOST:PORT --token T [--json]\n\
         check    --data FILE [--json]\n\n\
         defaults: state={DEFAULT_STATE} cell={DEFAULT_CELL}\n\
         listeners: 127.0.0.1:5353 [::1]:5353\n"
    )
}
