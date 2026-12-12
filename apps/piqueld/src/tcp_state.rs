//! The rows of `/proc/net/tcp*` tables.

/// One socket row of a `/proc/net/tcp*` table, whose columns read
/// `sl local_address rem_address st tx_queue:rx_queue tr:tm->when retrnsmt
/// uid timeout inode …`. Each column is `None` when the row is too short
/// for it, or doesn't parse.
pub(crate) struct TcpRow<'a>(Vec<&'a str>);

impl<'a> TcpRow<'a> {
    /// The [`state`](Self::state) of an open connection.
    pub(crate) const ESTABLISHED: &'static str = "01";
    /// The [`state`](Self::state) of a socket that accepts connections.
    pub(crate) const LISTEN: &'static str = "0A";

    /// The socket rows of `table`, after its header.
    pub(crate) fn rows(table: &'a str) -> impl Iterator<Item = Self> {
        table
            .lines()
            .skip(1)
            .map(|row| Self(row.split_whitespace().collect()))
    }

    /// The local address and port, as hexadecimal `ADDRESS:PORT`.
    pub(crate) fn local(&self) -> Option<&'a str> {
        self.0.get(1).copied()
    }

    /// The remote address and port, as hexadecimal `ADDRESS:PORT`.
    pub(crate) fn remote(&self) -> Option<&'a str> {
        self.0.get(2).copied()
    }

    /// The socket's TCP state, as the kernel's hexadecimal code, such as
    /// [`Self::LISTEN`].
    pub(crate) fn state(&self) -> Option<&'a str> {
        self.0.get(3).copied()
    }

    /// The user ID owning the socket.
    pub(crate) fn uid(&self) -> Option<u32> {
        self.0.get(7)?.parse().ok()
    }

    /// The socket's inode, 0 once no process holds it.
    pub(crate) fn inode(&self) -> Option<u64> {
        self.0.get(9)?.parse().ok()
    }
}
