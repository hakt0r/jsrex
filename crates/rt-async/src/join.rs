//! [`join_all`] — await a set of fallible tasks and collect the results.
//!
//! Go's `join` (as in `errgroup.Wait`) waits for a group of tasks, gathers their
//! results, and reports the first error. [`JoinAll`] does the same for a set of
//! futures: it polls them concurrently, keeps results in input order, and
//! short-circuits on the first `Err`, dropping the rest. Dropping the
//! `JoinAll` itself cancels every task at once — put it behind
//! [`cancellable`](crate::cancellable) and a scope can tear it down.

use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::task::{Context, Poll};

/// The future returned by [`join_all`].
///
/// `F` is the task future; each must output `Result<T, E>`. Results are gathered
/// in input order. The marker keeps `JoinAll` `Send`/`Sync` regardless of `E`.
pub struct JoinAll<F, T, E>
where
    F: Future<Output = Result<T, E>>,
{
    futures: Vec<Option<Pin<Box<F>>>>,
    /// Results, in input order. Boxed so `JoinAll` stays `Unpin` even when `T`
    /// is not (a `Vec<Option<T>>` would only be `Unpin` for `T: Unpin`).
    results: Box<[Option<T>]>,
    remaining: usize,
    _marker: PhantomData<fn() -> E>,
}

impl<F, T, E> Future for JoinAll<F, T, E>
where
    F: Future<Output = Result<T, E>>,
{
    type Output = Result<Vec<T>, E>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // `Vec<Option<Pin<Box<F>>>>` and the rest are `Unpin`, so the whole
        // struct is `Unpin` and this projection is sound without `unsafe`.
        let this = self.get_mut();

        for index in 0..this.futures.len() {
            let Some(mut future) = this.futures[index].take() else {
                continue;
            };
            match future.as_mut().poll(cx) {
                Poll::Ready(Ok(value)) => {
                    this.results[index] = Some(value);
                    this.remaining -= 1;
                }
                Poll::Ready(Err(error)) => {
                    // First error wins. The remaining futures are dropped when
                    // the caller drops this future.
                    return Poll::Ready(Err(error));
                }
                Poll::Pending => {
                    this.futures[index] = Some(future);
                }
            }
        }

        if this.remaining == 0 {
            let results = this
                .results
                .iter_mut()
                .map(|slot| slot.take().expect("join result filled on completion"))
                .collect();
            Poll::Ready(Ok(results))
        } else {
            Poll::Pending
        }
    }
}

/// Await every future in `futures`, collecting results in input order.
///
/// Returns `Ok(results)` once all tasks succeed, or the first `Err` to arrive
/// (short-circuiting the rest).
pub fn join_all<F, T, E, I>(futures: I) -> JoinAll<F, T, E>
where
    F: Future<Output = Result<T, E>>,
    I: IntoIterator<Item = F>,
{
    let futures: Vec<_> = futures.into_iter().map(|f| Some(Box::pin(f))).collect();
    let remaining = futures.len();
    JoinAll {
        results: (0..futures.len()).map(|_| None).collect(),
        futures,
        remaining,
        _marker: PhantomData,
    }
}

/// Alias for [`join_all`], mirroring the JS `join`.
pub fn join<F, T, E, I>(futures: I) -> JoinAll<F, T, E>
where
    F: Future<Output = Result<T, E>>,
    I: IntoIterator<Item = F>,
{
    join_all(futures)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::block_on;
    use std::time::Duration;

    /// One concrete future type, so the test vectors are homogeneous.
    async fn task(
        value: u32,
        delay_ms: u64,
        error: Option<&'static str>,
    ) -> Result<u32, &'static str> {
        if delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(delay_ms));
        }
        match error {
            Some(message) => Err(message),
            None => Ok(value),
        }
    }

    #[test]
    fn collects_all_results_in_order() {
        let futures = vec![task(1, 10, None), task(2, 0, None), task(3, 5, None)];
        let results = block_on(join_all(futures)).expect("all succeed");
        assert_eq!(results, vec![1, 2, 3]);
    }

    #[test]
    fn propagates_the_first_error() {
        let futures = vec![
            task(1, 0, None),
            task(2, 10, Some("second failed")),
            task(3, 30, Some("third failed")),
        ];
        let error = block_on(join_all(futures)).expect_err("must fail");
        assert_eq!(error, "second failed");
    }

    #[test]
    fn empty_join_is_empty_ok() {
        let futures: Vec<std::future::Ready<Result<u32, ()>>> = Vec::new();
        let results = block_on(join_all(futures)).expect("empty is ok");
        assert!(results.is_empty());
    }
}
