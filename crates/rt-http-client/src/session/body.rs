//! Request execution on a session: a one-shot round trip, and a streaming body
//! that owns the session until it ends.

use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::time::{Duration, Instant};

use rt_net::{
    register_stream, BodyStream, Chunk, FetchRequest, FetchStarted, FetchedResponse, Pulled, Url,
};

use rt_http_common::http2::H2Head;

use super::{build_request, into_headers, into_response, put, timeout, H2Session};

/// A live streaming response whose driver is a pooled session.
pub(crate) struct SessionBody {
    session: Option<H2Session>,
    pending: VecDeque<Vec<u8>>,
    done: bool,
    timeout: Duration,
    deadline: Instant,
}

impl SessionBody {
    fn new(mut session: H2Session, request: &FetchRequest, url: &Url) -> io::Result<Self> {
        session.submit(build_request(request, url)?, true)?;
        let timeout = request.timeout;
        Ok(Self {
            session: Some(session),
            pending: VecDeque::new(),
            done: false,
            timeout,
            deadline: Instant::now() + timeout,
        })
    }

    fn pump(&mut self) -> io::Result<()> {
        self.session
            .as_mut()
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotConnected, "rt-http h2: session closed")
            })?
            .pump()
    }

    fn take_head(&mut self) -> Option<H2Head> {
        self.session.as_mut().and_then(|s| s.take_head())
    }

    fn take_result(&mut self) -> Option<io::Result<rt_http_common::http2::H2Response>> {
        self.session.as_mut().and_then(|s| s.take_result())
    }

    async fn wait(&self) -> io::Result<()> {
        match self.session.as_ref() {
            Some(session) => session.wait().await,
            None => Ok(()),
        }
    }

    fn finish(&mut self) {
        let Some(mut session) = self.session.take() else {
            return;
        };
        session.release();
        if session.reusable() {
            put(session);
        } else {
            session.close();
        }
    }

    async fn next(&mut self) -> io::Result<Pulled> {
        let mut chunks = Vec::new();
        loop {
            self.pump()?;
            let Some(session) = self.session.as_mut() else {
                return Ok(Pulled { chunks, done: true });
            };
            for chunk in session.take_chunks() {
                self.pending.push_back(chunk);
            }
            if let Some(Err(e)) = session.take_result() {
                return Err(e);
            }
            if session.body_done() {
                self.done = true;
            }
            if !self.pending.is_empty() {
                self.deadline = Instant::now() + self.timeout;
            }
            while let Some(data) = self.pending.pop_front() {
                chunks.push(Chunk::Owned(data));
            }
            if !chunks.is_empty() || self.done {
                if self.done {
                    self.finish();
                }
                return Ok(Pulled {
                    chunks,
                    done: self.done,
                });
            }
            if Instant::now() >= self.deadline {
                return Err(timeout());
            }
            self.wait().await?;
        }
    }
}

impl BodyStream for SessionBody {
    fn pull<'a>(&'a mut self) -> Pin<Box<dyn Future<Output = io::Result<Pulled>> + 'a>> {
        Box::pin(self.next())
    }

    fn cancel(&mut self) {
        self.finish();
    }
}

impl Drop for SessionBody {
    fn drop(&mut self) {
        if self.done {
            self.finish();
        } else if let Some(mut session) = self.session.take() {
            session.close();
        }
    }
}

/// Run one non-streaming exchange on `session`.
pub(crate) async fn roundtrip(
    mut session: H2Session,
    request: &FetchRequest,
    url: &Url,
    deadline: Instant,
) -> io::Result<FetchedResponse> {
    session.submit(build_request(request, url)?, false)?;
    loop {
        session.pump()?;
        if let Some(result) = session.take_result() {
            let response = result?;
            session.release();
            if session.reusable() {
                put(session);
            }
            return Ok(into_response(response));
        }
        if Instant::now() >= deadline {
            return Err(timeout());
        }
        session.wait().await?;
    }
}

/// Submit a streaming request and return once its head is known. The body stays
/// registered with the shared stream registry and owns the session until done.
pub(crate) async fn start_stream(
    session: H2Session,
    request: &FetchRequest,
    url: &Url,
    deadline: Instant,
) -> io::Result<FetchStarted> {
    let mut body = SessionBody::new(session, request, url)?;
    loop {
        body.pump()?;
        if let Some(head) = body.take_head() {
            let id = register_stream(Box::new(body));
            return Ok(FetchStarted {
                id,
                status: head.status,
                reason: head.reason,
                headers: into_headers(head.headers),
            });
        }
        if let Some(Err(e)) = body.take_result() {
            return Err(e);
        }
        if Instant::now() >= deadline {
            return Err(timeout());
        }
        body.wait().await?;
    }
}
