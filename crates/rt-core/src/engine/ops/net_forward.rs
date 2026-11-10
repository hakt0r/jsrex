use std::io;

use deno_core::op2;
use deno_core::OpState;
use tokio::sync::oneshot;

use super::super::super::wire::{BodyBytes, Bytes};
use super::super::super::{forward, RuntimeState};

#[op2(fast)]
pub(crate) fn op_net_request_forward_id() -> u32 {
    forward::next_id()
}

#[op2(fast)]
pub(crate) fn op_net_request_forward_cancel(id: u32) -> bool {
    forward::cancel(id)
}

#[op2]
#[serde]
pub(crate) async fn op_net_request_forward(
    id: u32,
    #[string] channel: String,
    #[string] method: String,
    #[string] url: String,
    #[string] headers: String,
    #[string] trailers: String,
    #[serde] body: Option<BodyBytes>,
) -> Result<ForwardReply, io::Error> {
    let (reply, receiver) = oneshot::channel();
    let job = forward::Job {
        id,
        method,
        url,
        headers,
        trailers,
        body: body.map(|bytes| bytes.0).unwrap_or_default(),
        reply,
    };
    let active = forward::Active::begin(id)?;
    forward::push(channel, job)?;
    let response = tokio::select! {
        result = receiver => result.map_err(|_| receiver_gone())?,
        () = active.cancelled() => return Err(cancelled()),
    };
    Ok(ForwardReply {
        status: response.status,
        headers: response.headers,
        body: Bytes(response.body),
        body_file: response.body_file,
    })
}

fn receiver_gone() -> io::Error {
    io::Error::new(
        io::ErrorKind::BrokenPipe,
        "rt:net: the forwarding receiver is gone",
    )
}

fn cancelled() -> io::Error {
    io::Error::new(
        io::ErrorKind::Interrupted,
        "rt:net: forwarded request was cancelled",
    )
}

#[op2]
#[serde]
pub(crate) fn op_net_request_take(
    state: &mut OpState,
    #[string] channel: String,
) -> Result<Vec<ForwardedRequestReply>, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    rt.forwarded.retain(|_, reply| !reply.is_closed());
    let room = forward::MAX_INFLIGHT.saturating_sub(rt.forwarded.len());
    let jobs = forward::take(&channel, room.min(forward::MAX_BATCH))?;
    let mut replies = Vec::with_capacity(jobs.len());
    for job in jobs {
        rt.forwarded.insert(job.id, job.reply);
        replies.push(ForwardedRequestReply {
            id: job.id,
            method: job.method,
            url: job.url,
            headers: job.headers,
            trailers: job.trailers,
            body: Bytes(job.body),
        });
    }
    Ok(replies)
}

/// `op_net_request_wait` — block until this channel has work (or the fallback
/// timeout elapses). Returns whether a job is queued.
#[op2]
pub(crate) async fn op_net_request_wait(#[string] channel: String) -> Result<bool, io::Error> {
    Ok(forward::wait(&channel, std::time::Duration::from_millis(500)).await)
}

#[op2]
pub(crate) fn op_net_request_respond(
    state: &mut OpState,
    id: u32,
    status: u16,
    #[string] headers: String,
    #[serde] body: Option<BodyBytes>,
    #[string] body_file: Option<String>,
) -> Result<(), io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(reply) = rt.forwarded.remove(&id) else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "rt:net: forwarded request is no longer awaiting a response",
        ));
    };
    reply
        .send(forward::ForwardedResponse {
            status,
            headers,
            body: body.map(|bytes| bytes.0).unwrap_or_default(),
            body_file,
        })
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::BrokenPipe,
                "rt:net: the forwarding sender is gone",
            )
        })
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct ForwardedRequestReply {
    id: u32,
    method: String,
    url: String,
    headers: String,
    trailers: String,
    body: Bytes,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct ForwardReply {
    status: u16,
    headers: String,
    body: Bytes,
    #[serde(rename = "bodyFile")]
    body_file: Option<String>,
}
