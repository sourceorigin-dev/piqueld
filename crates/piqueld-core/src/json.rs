//! The JSON of this crate's own types.

use serde::Serialize;

/// The JSON of `value`, whose type holds only what JSON can, with strings as
/// map keys.
///
/// # Panics
///
/// Panics if `value` doesn't serialize.
#[expect(
    clippy::expect_used,
    reason = "Contract types with string-keyed maps always serialize to JSON."
)]
pub(crate) fn contract_json(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("contract types with string-keyed maps are JSON-compatible")
}
