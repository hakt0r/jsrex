use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

struct Done {
    finished: bool,
    waker: Option<Waker>,
}

/// Drives `Queue::on_submitted_work_done` to completion. `wgpu` only invokes
/// queue callbacks from `Device::poll`, so each poll waits briefly and then
/// re-schedules itself.
pub(crate) struct WorkDoneFuture {
    device: wgpu::Device,
    state: Arc<Mutex<Done>>,
}

impl WorkDoneFuture {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let state = Arc::new(Mutex::new(Done {
            finished: false,
            waker: None,
        }));
        let slot = Arc::clone(&state);
        queue.on_submitted_work_done(move || {
            let mut done = lock(&slot);
            done.finished = true;
            if let Some(waker) = done.waker.take() {
                waker.wake();
            }
        });
        Self {
            device: device.clone(),
            state,
        }
    }
}

impl Future for WorkDoneFuture {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if lock(&self.state).finished {
            return Poll::Ready(());
        }
        lock(&self.state).waker = Some(cx.waker().clone());
        let _ = self.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_millis(2)),
        });
        if lock(&self.state).finished {
            return Poll::Ready(());
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
