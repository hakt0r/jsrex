use std::future::Future;
use std::sync::OnceLock;
use std::task::Poll;
use std::time::Duration;

use deno_core::error::{CoreError, CoreErrorKind};
use deno_core::{JsRuntime, PollEventLoopOptions};

/// The JS loop owns the thread while a listener, timer, or watcher is alive, so
/// V8's own idle tasks never run. Without an explicit low-memory notification,
/// pages freed by a transient burst (a catalog refresh, a frame's garbage) stay
/// committed for the life of the process.
const TRIM_EVERY: Duration = Duration::from_secs(30);

/// An allocator-level trim that runs after V8 releases its pages. The binary
/// owns the allocator, so it registers the purge hook here.
static TRIM_HOOK: OnceLock<fn()> = OnceLock::new();

pub fn set_trim_hook(hook: fn()) {
    let _ = TRIM_HOOK.set(hook);
}

/// Drive `fut` alongside the event loop, and every [`TRIM_EVERY`] ask V8 to
/// release freed heap pages (which also runs pending finalizers).
pub(crate) async fn drive<T, E>(
    js: &mut JsRuntime,
    fut: impl Future<Output = Result<T, E>>,
    options: PollEventLoopOptions,
) -> Result<T, CoreError>
where
    CoreError: From<E>,
{
    let mut fut = Box::pin(fut);
    let mut sleep = Box::pin(tokio::time::sleep(TRIM_EVERY));
    std::future::poll_fn(|cx| {
        if let Poll::Ready(value) = fut.as_mut().poll(cx) {
            return Poll::Ready(value.map_err(CoreError::from));
        }
        if let Poll::Ready(result) = js.poll_event_loop(cx, options) {
            result?;
            if let Poll::Ready(value) = fut.as_mut().poll(cx) {
                return Poll::Ready(value.map_err(CoreError::from));
            }
            return Poll::Ready(Err(CoreErrorKind::PendingPromiseResolution.into_box()));
        }
        if sleep.as_mut().poll(cx).is_ready() {
            js.v8_isolate().low_memory_notification();
            if let Some(trim) = TRIM_HOOK.get() {
                trim();
            }
            sleep.as_mut().reset(tokio::time::Instant::now() + TRIM_EVERY);
        }
        Poll::Pending
    })
    .await
}
