//! Error text with its causes.

use std::error::Error;

/// Renders an error with the causes it keeps, for log lines and the failure
/// texts stored for the API: what `{:#}` prints for an `anyhow::Error`.
///
/// Use it rather than `{:#}`, which adds the causes only for an
/// `anyhow::Error`, or a walk of `source()` by hand, which repeats a cause
/// its wrapper already printed.
pub trait ErrorChain: Error + Sized {
    /// This error and its causes, joined as `outer: inner`. A cause that
    /// prints what the error wrapping it printed, as an enum variant that
    /// only forwards its source does, appears once.
    #[must_use]
    fn chain(&self) -> String {
        let mut texts: Vec<String> = Vec::new();
        for error in std::iter::successors(Some(self as &dyn Error), |error| (*error).source()) {
            let text = error.to_string();
            if texts.last() != Some(&text) {
                texts.push(text);
            }
        }
        texts.join(": ")
    }

    /// [`chain`](Self::chain) on one line, for a log event: its text as a
    /// string's `Debug` writes it, without the quotes, so line breaks, control
    /// characters, backslashes and double quotes are escaped. A cause that
    /// prints a command's output keeps the event one line in the journal, and
    /// a literal `\r` stays apart from a carriage return.
    #[must_use]
    fn chain_line(&self) -> String {
        let quoted = format!("{:?}", self.chain());
        quoted[1..quoted.len() - 1].to_owned()
    }
}

impl<E: Error> ErrorChain for E {}

#[cfg(test)]
mod tests {
    use super::ErrorChain as _;

    /// A cause kept as `#[source]` appears after the error's own text.
    #[test]
    fn chain_joins_each_cause() {
        #[derive(Debug, thiserror::Error)]
        #[error("outer")]
        struct Outer(#[source] std::io::Error);
        let error = Outer(std::io::Error::other("inner"));
        assert_eq!(error.chain(), "outer: inner");
    }

    /// A cause's line breaks, alone or as CRLF, and control characters are
    /// escaped, so the chain logs as one line; a literal backslash is
    /// escaped too, so it never reads as an escaped line break.
    #[test]
    fn chain_line_escapes_line_breaks_and_control_characters() {
        #[derive(Debug, thiserror::Error)]
        #[error("git failed:\nstderr: {0}")]
        struct Failed(&'static str);
        assert_eq!(
            Failed("checking remote\rfatal: no repository\r\n").chain_line(),
            "git failed:\\nstderr: checking remote\\rfatal: no repository\\r\\n"
        );
        assert_eq!(
            Failed("checking remote\\rfatal").chain_line(),
            "git failed:\\nstderr: checking remote\\\\rfatal"
        );
        assert_eq!(
            Failed("can't read\u{1b}[0m").chain_line(),
            "git failed:\\nstderr: can't read\\u{1b}[0m"
        );
    }

    /// A wrapper that restates its source's message adds nothing.
    #[test]
    fn chain_prints_a_repeated_message_once() {
        #[derive(Debug, thiserror::Error)]
        #[error("{0}")]
        struct Forwarding(#[source] std::io::Error);
        let error = Forwarding(std::io::Error::other("inner"));
        assert_eq!(error.chain(), "inner");
    }
}
