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

/// A smaller checkout can use space while a larger one waits.
#[tokio::test]
async fn a_waiting_checkout_does_not_block_one_that_fits() {
    let budget = DiskBudget::new(limit(10));
    let held = budget.reserve(6).await.expect("6 bytes fit in 10");
    let large = budget.reserve(8);
    tokio::pin!(large);
    assert!(large.as_mut().now_or_never().is_none());
    let _small = budget
        .reserve(2)
        .now_or_never()
        .expect("2 bytes fit immediately")
        .expect("2 bytes fit beside 6");
    drop(held);
    large
        .await
        .expect("8 bytes fit beside 2 once 6 are released");
}
