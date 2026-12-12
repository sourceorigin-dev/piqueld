//! Text fields of the dashboard's forms.

use std::str::FromStr;

/// Parses a form field's `text`, or returns `error()`, which says what to
/// enter there.
#[cfg_attr(
    dylint_lib = "standard_lints",
    expect(
        map_err_ignore,
        reason = "the form states what to enter, which a parse error cannot improve on"
    )
)]
pub(crate) fn parse<T: FromStr, E>(text: &str, error: impl FnOnce() -> E) -> Result<T, E> {
    text.parse().map_err(|_| error())
}
