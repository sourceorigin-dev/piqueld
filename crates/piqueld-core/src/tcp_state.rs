//! The rows of `/proc/net/tcp*` tables.

/// One socket row of a `/proc/net/tcp*` table, whose columns read
/// `sl local_address rem_address st tx_queue:rx_queue tr:tm->when retrnsmt
/// uid timeout inode …`. Each column is `None` when the row is too short
/// for it, or doesn't parse.
pub struct TcpRow<'a>(Vec<&'a str>);

impl<'a> TcpRow<'a> {
    /// The [`state`](Self::state) of an open connection.
    pub const ESTABLISHED: &'static str = "01";
    /// The [`state`](Self::state) of a socket that accepts connections.
    pub const LISTEN: &'static str = "0A";

    /// The socket rows of `table`, after its header.
    pub fn rows(table: &'a str) -> impl Iterator<Item = Self> {
        table
            .lines()
            .skip(1)
            .map(|row| Self(row.split_whitespace().collect()))
    }

    /// The local address and port, as hexadecimal `ADDRESS:PORT`.
    #[must_use]
    pub fn local(&self) -> Option<&'a str> {
        self.0.get(1).copied()
    }

    /// The remote address and port, as hexadecimal `ADDRESS:PORT`.
    #[must_use]
    pub fn remote(&self) -> Option<&'a str> {
        self.0.get(2).copied()
    }

    /// The socket's TCP state, as the kernel's hexadecimal code, such as
    /// [`Self::LISTEN`].
    #[must_use]
    pub fn state(&self) -> Option<&'a str> {
        self.0.get(3).copied()
    }

    /// The user ID owning the socket.
    #[must_use]
    pub fn uid(&self) -> Option<u32> {
        self.0.get(7)?.parse().ok()
    }

    /// The socket's inode, 0 once no process holds it.
    #[must_use]
    pub fn inode(&self) -> Option<u64> {
        self.0.get(9)?.parse().ok()
    }

    /// The local ports of the [`Self::LISTEN`] sockets of `table`, on any
    /// address:
    ///
    /// ```text
    ///   0: 00000000:0019 00000000:0000 0A …  -> 25
    /// ```
    pub fn listening_ports(table: &'a str) -> impl Iterator<Item = u16> + 'a {
        Self::rows(table).filter_map(|row| {
            let port = u16::from_str_radix(row.local()?.rsplit_once(':')?.1, 16).ok()?;
            (row.state() == Some(Self::LISTEN)).then_some(port)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::TcpRow;

    #[test]
    fn listeners_on_any_address_are_found() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue\n\
            0: 0100007F:1F90 00000000:0000 0A 00000000:00000000\n\
            1: 0A00000A:01BB 00000000:0000 0A 00000000:00000000\n\
            2: 0100007F:0050 0100007F:9C40 01 00000000:00000000\n\
            3: 00000000000000000000000000000000:01D1 00000000000000000000000000000000:0000 0A 00000000:00000000\n";
        assert_eq!(
            TcpRow::listening_ports(table).collect::<Vec<_>>(),
            [8080, 443, 465],
            "a listener on any address counts, IPv6 included; an established connection does not"
        );
    }
}
