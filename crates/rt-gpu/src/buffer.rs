use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use crate::{Error, MapMode};

/// A GPU buffer. Cloning shares the underlying `wgpu` handle.
#[derive(Clone, Debug)]
pub struct Buffer {
    pub(crate) inner: wgpu::Buffer,
    size: u64,
    usage: wgpu::BufferUsages,
}

impl Buffer {
    pub(crate) fn new(inner: wgpu::Buffer, size: u64, usage: wgpu::BufferUsages) -> Self {
        Self { inner, size, usage }
    }

    /// Allocated size in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    pub(crate) fn has_usage(&self, usage: wgpu::BufferUsages) -> bool {
        self.usage.contains(usage)
    }

    /// Release the allocation. The handle may not be used afterwards.
    pub fn destroy(&self) {
        self.inner.destroy();
    }
}

struct MapState {
    result: Mutex<Option<Result<(), wgpu::BufferAsyncError>>>,
    waker: Mutex<Option<Waker>>,
}

/// Drives `BufferSlice::map_async` to completion. `wgpu` only invokes map
/// callbacks from `Device::poll`, so each poll waits briefly for GPU progress
/// and then re-schedules itself. There is no thread and no global loop.
pub(crate) struct MapFuture {
    device: wgpu::Device,
    state: Arc<MapState>,
}

impl MapFuture {
    pub(crate) fn new(
        device: wgpu::Device,
        buffer: &Buffer,
        mode: MapMode,
        offset: u64,
        end: u64,
    ) -> Self {
        let state = Arc::new(MapState {
            result: Mutex::new(None),
            waker: Mutex::new(None),
        });
        let slot = Arc::clone(&state);
        buffer
            .inner
            .slice(offset..end)
            .map_async(mode.to_wgpu(), move |result| {
                *lock(&slot.result) = Some(result);
                if let Some(waker) = lock(&slot.waker).take() {
                    waker.wake();
                }
            });
        Self { device, state }
    }

    fn take(&self) -> Option<Result<(), Error>> {
        lock(&self.state.result).take().map(|result| {
            result.map_err(|error| Error::Buffer(format!("mapAsync failed: {error:?}")))
        })
    }
}

impl Future for MapFuture {
    type Output = Result<(), Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if let Some(result) = self.take() {
            return Poll::Ready(result);
        }
        *lock(&self.state.waker) = Some(cx.waker().clone());
        let _ = self.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_millis(2)),
        });
        match self.take() {
            Some(result) => Poll::Ready(result),
            None => {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
