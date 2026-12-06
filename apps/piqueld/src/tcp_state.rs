//! The rows of `/proc/net/tcp*` tables, and their socket state column.

/// One socket row of a `/proc/net/tcp*` table, whose columns read
/// `sl local_address rem_address st tx_queue:rx_queue tr:tm->when retrnsmt
/// uid timeout inode …`. Each column is `None` when the row is too short
/// for it, or doesn't parse.
pub(crate) struct TcpRow<'a>(Vec<&'a str>);

impl<'a> TcpRow<'a> {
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

    /// The socket's TCP state.
    pub(crate) fn state(&self) -> Option<TcpState> {
        TcpState::parse(self.0.get(3)?)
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

/// A socket's TCP state, as the kernel lists it.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum TcpState {
    /// `01`: a connection is open.
    Established,
    /// `02`: a connection request was sent.
    SynSent,
    /// `03`: a connection request was received.
    SynRecv,
    /// `04`: the socket is closed and the connection is shutting down.
    FinWait1,
    /// `05`: the connection is closed, and the socket waits for the remote end to shut down.
    FinWait2,
    /// `06`: the socket waits after close to handle packets still in the network.
    TimeWait,
    /// `07`: the socket isn't in use.
    Close,
    /// `08`: the remote end shut down, and the socket waits for it to close.
    CloseWait,
    /// `09`: the remote end shut down and the socket closed, waiting for an acknowledgement.
    LastAck,
    /// `0A`: the socket accepts connections.
    Listen,
    /// `0B`: both sockets shut down, but not all data was sent.
    Closing,
    /// `0C`: a connection request was received, before the listener accepts it.
    NewSynRecv,
}

impl TcpState {
    /// The state a row's hexadecimal `st` column names; `None` for one the
    /// kernel doesn't define.
    pub(crate) fn parse(column: &str) -> Option<Self> {
        Some(match column {
            "01" => Self::Established,
            "02" => Self::SynSent,
            "03" => Self::SynRecv,
            "04" => Self::FinWait1,
            "05" => Self::FinWait2,
            "06" => Self::TimeWait,
            "07" => Self::Close,
            "08" => Self::CloseWait,
            "09" => Self::LastAck,
            "0A" => Self::Listen,
            "0B" => Self::Closing,
            "0C" => Self::NewSynRecv,
            _ => return None,
        })
    }
}
