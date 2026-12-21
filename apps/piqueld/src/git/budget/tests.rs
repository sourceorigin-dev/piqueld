use super::*;
use std::time::Duration;

/// `bytes` as a limit.
fn limit(bytes: u64) -> NonZeroU64 {
    NonZeroU64::new(bytes).expect("the limit is positive")
}

/// Whether `reservation` is still waiting a moment later.
async fn waits<T>(reservation: &mut std::pin::Pin<&mut impl Future<Output = T>>) -> bool {
    tokio::time::timeout(Duration::from_millis(50), reservation.as_mut())
        .await
        .is_err()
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
        waits(&mut waiting).await,
        "8 bytes are held over a limit of 4"
    );
    drop(held);
    let small = waiting.await.expect("2 bytes fit in 4 once 8 are released");

    let waiting = budget.reserve(4);
    tokio::pin!(waiting);
    assert!(waits(&mut waiting).await, "2 of 4 bytes are held");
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
    assert!(waits(&mut waiting).await, "6 of 10 bytes are held");
    budget.resize(limit(7));
    assert_eq!(waiting.await.err().map(|error| error.limit), Some(7));
}

/// Waiting reservations go in the order they asked, so a small one never
/// overtakes a larger one that waited first.
#[tokio::test]
async fn waiting_reservations_go_in_order() {
    let budget = DiskBudget::new(limit(10));
    let held = budget.reserve(6).await.expect("6 bytes fit in 10");
    let first = budget.reserve(8);
    tokio::pin!(first);
    assert!(waits(&mut first).await, "6 of 10 bytes are held");
    let second = budget.reserve(1);
    tokio::pin!(second);
    assert!(
        waits(&mut second).await,
        "the first reservation waits ahead"
    );
    drop(held);
    let first = first.await.expect("8 bytes fit once 6 are released");
    assert!(second.await.is_ok(), "1 byte fits beside 8");
    drop(first);
}
