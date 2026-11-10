use std::io;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use rt_cells::Cell;
use tokio::net::{TcpListener, TcpStream};

use super::frame::{self, Frame, Kind};
use crate::cell::{publish_valid, HEADER, KEY};
use crate::server::Shared;
use crate::zone;

const IO_TIMEOUT: Duration = Duration::from_secs(30);
const ACCEPT_POLL: Duration = Duration::from_millis(200);

pub async fn serve(
    listener: TcpListener,
    cell: Cell,
    token: Option<String>,
    shared: Arc<Shared>,
) -> io::Result<()> {
    loop {
        if shared.stopped() {
            return Ok(());
        }
        match tokio::time::timeout(ACCEPT_POLL, listener.accept()).await {
            Ok(Ok((stream, _))) => {
                tokio::spawn(handle(stream, cell.clone(), token.clone(), Arc::clone(&shared)));
            }
            Ok(Err(error)) => return Err(error),
            Err(_) => {}
        }
    }
}

async fn handle(mut stream: TcpStream, cell: Cell, token: Option<String>, shared: Arc<Shared>) {
    let conversing = converse(&mut stream, &cell, token.as_deref(), &shared);
    let _ = tokio::time::timeout(IO_TIMEOUT, conversing).await;
}

async fn converse(
    stream: &mut TcpStream,
    cell: &Cell,
    token: Option<&str>,
    shared: &Shared,
) -> io::Result<()> {
    let hello = match frame::read_frame(stream).await {
        Ok(hello) => hello,
        Err(error) => return reject(stream, frame::MALFORMED, &error.to_string()).await,
    };
    if hello.kind != Kind::Hello {
        return reject(stream, frame::UNAUTHORIZED, "hello required").await;
    }
    if !authorized(token, &hello.payload) {
        return reject(stream, frame::UNAUTHORIZED, "invalid token").await;
    }
    let request = match frame::read_frame(stream).await {
        Ok(request) => request,
        Err(error) => return reject(stream, frame::MALFORMED, &error.to_string()).await,
    };
    dispatch(stream, request, cell, shared).await
}

async fn dispatch(
    stream: &mut TcpStream,
    request: Frame,
    cell: &Cell,
    shared: &Shared,
) -> io::Result<()> {
    match request.kind {
        Kind::StatusReq => reply_status(stream, cell, shared).await,
        Kind::ZoneReq => reply_zone(stream, cell).await,
        Kind::ExportReq => reply_export(stream, cell, &request.payload).await,
        Kind::Segment => apply(stream, cell, shared, &request.payload, true).await,
        Kind::Snapshot => apply(stream, cell, shared, &request.payload, false).await,
        Kind::Publish => publish(stream, cell, shared, &request.payload).await,
        other => reject(stream, frame::UNSUPPORTED, &format!("unsupported {other:?}")).await,
    }
}

async fn reply_export(stream: &mut TcpStream, cell: &Cell, payload: &[u8]) -> io::Result<()> {
    let from = match frame::parse_export_req(payload) {
        Ok(from) => from,
        Err(error) => return reject(stream, frame::MALFORMED, &error.to_string()).await,
    };
    let segment = match cell.export(from) {
        Ok(segment) => segment,
        Err(error) => return reject(stream, frame::APPLY_FAILED, &error.to_string()).await,
    };
    let export = if segment.snapshot_required() {
        let snapshot = match cell.export_snapshot() {
            Ok(snapshot) => snapshot,
            Err(error) => return reject(stream, frame::APPLY_FAILED, &error.to_string()).await,
        };
        frame::Export {
            seq: snapshot.seq,
            cv: snapshot.cv,
            snapshot: true,
            bytes: snapshot.bytes,
        }
    } else {
        let bytes = match segment.encode() {
            Ok(bytes) => bytes,
            Err(error) => return reject(stream, frame::MALFORMED, &error.to_string()).await,
        };
        frame::Export {
            seq: segment.seq(),
            cv: cell.cv(),
            snapshot: false,
            bytes,
        }
    };
    frame::write_frame(stream, Kind::ExportRep, &export.encode()?).await
}

async fn reply_zone(stream: &mut TcpStream, cell: &Cell) -> io::Result<()> {
    let text = match cell.get(KEY) {
        Ok(Some(bytes)) => match bytes.strip_prefix(HEADER) {
            Some(body) => match std::str::from_utf8(body) {
                Ok(text) => text.to_string(),
                Err(_) => return reject(stream, frame::MALFORMED, "zone blob is not UTF-8").await,
            },
            None => return reject(stream, frame::MALFORMED, "zone blob has no header").await,
        },
        Ok(None) => String::new(),
        Err(error) => return reject(stream, frame::APPLY_FAILED, &error.to_string()).await,
    };
    let zone = frame::Zone {
        seq: cell.seq(),
        cv: cell.cv(),
        text,
    };
    frame::write_frame(stream, Kind::ZoneRep, &zone.encode()?).await
}

async fn reply_status(stream: &mut TcpStream, cell: &Cell, shared: &Shared) -> io::Result<()> {
    let status = frame::Status {
        seq: cell.seq(),
        cv: cell.cv(),
        serving_seq: shared.serving_seq.load(Ordering::SeqCst),
    };
    frame::write_frame(stream, Kind::StatusRep, &status.encode()).await
}

async fn apply(
    stream: &mut TcpStream,
    cell: &Cell,
    shared: &Shared,
    payload: &[u8],
    segment: bool,
) -> io::Result<()> {
    let applied = if segment {
        cell.apply_segment(payload)
    } else {
        cell.apply_snapshot(payload)
    };
    match applied {
        Ok(applied) => {
            shared.stats.cell_applies.fetch_add(1, Ordering::Relaxed);
            let ack = frame::Ack {
                seq: applied.seq,
                cv: applied.cv,
                applied: applied.applied,
                epoch: applied.epoch,
            };
            frame::write_frame(stream, Kind::Ack, &ack.encode()).await
        }
        Err(error) => {
            shared.stats.cell_failures.fetch_add(1, Ordering::Relaxed);
            let message = error.to_string();
            let code = if message.contains("gap") || message.contains("stale") {
                frame::GAP
            } else {
                frame::APPLY_FAILED
            };
            reject(stream, code, &message).await
        }
    }
}

async fn publish(
    stream: &mut TcpStream,
    cell: &Cell,
    shared: &Shared,
    payload: &[u8],
) -> io::Result<()> {
    let Ok((if_seq, owner, data)) = frame::parse_publish(payload) else {
        return reject(stream, frame::MALFORMED, "malformed publish").await;
    };
    let current = cell.seq();
    if if_seq != 0 && if_seq != current {
        shared.stats.cell_failures.fetch_add(1, Ordering::Relaxed);
        let message = format!("conflict current_seq={current}");
        return reject(stream, frame::CONFLICT, &message).await;
    }
    if let Err(error) = zone::parse(data) {
        shared.stats.cell_failures.fetch_add(1, Ordering::Relaxed);
        return reject(stream, frame::INVALID, &error.to_string()).await;
    }
    match publish_valid(cell, data, owner) {
        Ok(published) => {
            shared.stats.cell_applies.fetch_add(1, Ordering::Relaxed);
            let ack = frame::Ack {
                seq: published.seq,
                cv: published.cv,
                applied: 1,
                epoch: published.epoch,
            };
            frame::write_frame(stream, Kind::Ack, &ack.encode()).await
        }
        Err(error) => {
            shared.stats.cell_failures.fetch_add(1, Ordering::Relaxed);
            reject(stream, frame::PUBLISH_FAILED, &error.to_string()).await
        }
    }
}

async fn reject(stream: &mut TcpStream, code: u16, message: &str) -> io::Result<()> {
    let payload = frame::error_payload(code, message);
    frame::write_frame(stream, Kind::Error, &payload).await
}

fn authorized(token: Option<&str>, presented: &[u8]) -> bool {
    match token {
        None => true,
        Some(expected) => constant_time_eq(presented, expected.as_bytes()),
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let mut difference = u8::from(left.len() != right.len());
    for index in 0..left.len().max(right.len()) {
        difference |= left.get(index).copied().unwrap_or(0) ^ right.get(index).copied().unwrap_or(0);
    }
    difference == 0
}
