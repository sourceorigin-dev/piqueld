use super::*;
use futures_util::FutureExt;

/// `bytes` as a limit.
fn limit(bytes: u64) -> NonZeroU64 {
    NonZeroU64::new(bytes).expect("the limit is positive")
}

/// Lowering the limit keeps what is held and its accounting: a waiting
/// reservation goes only once enough is released, and raising the limit
/// lets it go at once.
#[tokio::test]
async fn a_lower_limit_keeps_what_is_held_and_a_higher_one_admits_waiters() {
    let budget = DiskBudget::new(limit(10));
    let held = budget.reserve(8).await.expect("8 bytes fit in 10");
    budget.resize(limit(4));
    let waiting = budget.reserve(2);
    tokio::pin!(waiting);
    assert!(
        waiting.as_mut().now_or_never().is_none(),
        "8 bytes are held over a limit of 4"
    );
    drop(held);
    let small = waiting.await.expect("2 bytes fit in 4 once 8 are released");

    let waiting = budget.reserve(4);
    tokio::pin!(waiting);
    assert!(
        waiting.as_mut().now_or_never().is_none(),
        "2 of 4 bytes are held"
    );
    budget.resize(limit(6));
    let large = waiting.await.expect("4 more bytes fit in 6");
    assert_eq!(small.bytes() + large.bytes(), 6);
}

/// A reservation larger than the limit is refused, including one already
/// waiting when the limit drops below it.
#[tokio::test]
async fn reservations_that_can_no_longer_fit_are_refused() {
    let budget = DiskBudget::new(limit(10));
    assert_eq!(
        budget.reserve(11).await.err().map(|error| error.limit),
        Some(10)
    );
    let _held = budget.reserve(6).await.expect("6 bytes fit in 10");
    let waiting = budget.reserve(8);
    tokio::pin!(waiting);
    assert!(
        waiting.as_mut().now_or_never().is_none(),
        "6 of 10 bytes are held"
    );
    budget.resize(limit(7));
    assert_eq!(waiting.await.err().map(|error| error.limit), Some(7));
}

/// A smaller request keeps its place across limit changes, even when it
/// could fit before the first request. Cancelling the first lets it proceed.
#[tokio::test]
async fn reservations_wait_in_order_until_admitted_or_cancelled() {
    let budget = DiskBudget::new(limit(10));
    let _held = budget.reserve(6).await.expect("6 bytes fit in 10");
    let mut first = Box::pin(budget.reserve(8));
    let mut second = Box::pin(budget.reserve(3));
    assert!(first.as_mut().now_or_never().is_none());
    assert!(second.as_mut().now_or_never().is_none());

    let mut third = Box::pin(budget.reserve(1));
    assert!(third.as_mut().now_or_never().is_none());
    budget.resize(limit(9));
    assert!(second.as_mut().now_or_never().is_none());
    drop(first);
    assert!(third.as_mut().now_or_never().is_none());
    let _second = second.await.expect("3 bytes fit beside 6");
    assert!(third.as_mut().now_or_never().is_none());
    budget.resize(limit(10));
    third.await.expect("1 byte fits beside 9");
}

/// Lowering the limit rejects an oversized waiter even behind a blocked one.
#[tokio::test]
async fn a_request_can_be_refused_before_its_turn() {
    let budget = DiskBudget::new(limit(10));
    let _held = budget.reserve(6).await.expect("6 bytes fit in 10");
    let mut first = std::pin::pin!(budget.reserve(5));
    let mut second = Box::pin(budget.reserve(8));
    assert!(first.as_mut().now_or_never().is_none());
    assert!(second.as_mut().now_or_never().is_none());
    budget.resize(limit(7));
    let refused = second
        .now_or_never()
        .expect("the second request cannot fit");
    assert_eq!(refused.err().map(|error| error.limit), Some(7));
    assert!(first.as_mut().now_or_never().is_none());
}
