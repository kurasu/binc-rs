//! Timers for the browser, with the names of those in tokio

use futures_util::future::{Either, select};
use std::pin::pin;
use std::time::Duration;
pub(crate) use web_time::Instant;

pub(crate) async fn sleep_until(time: Instant) {
    let duration = time.saturating_duration_since(Instant::now());
    gloo_timers::future::sleep(duration).await;
}

pub(crate) async fn timeout<F: Future>(limit: Duration, future: F) -> Result<F::Output, ()> {
    match select(pin!(future), pin!(gloo_timers::future::sleep(limit))).await {
        Either::Left((result, _)) => Ok(result),
        Either::Right(_) => Err(()),
    }
}
