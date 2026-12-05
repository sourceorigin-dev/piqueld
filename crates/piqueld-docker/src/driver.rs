//! The drivers of Docker networks and volumes.

/// A Docker network or volume driver, as the Engine names it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Driver {
    /// `bridge`: a single host's network.
    Bridge,
    /// `host`: the host's own network stack.
    Host,
    /// `overlay`: a Swarm network across nodes.
    Overlay,
    /// `ipvlan`: addresses on a parent interface, sharing its MAC address.
    Ipvlan,
    /// `macvlan`: addresses on a parent interface, each with a MAC address.
    Macvlan,
    /// `null`: no network, the `none` network's driver.
    Null,
    /// `local`: a volume on the node's disk.
    Local,
    /// A driver a plugin provides.
    Plugin,
}

impl From<&str> for Driver {
    fn from(name: &str) -> Self {
        match name {
            "bridge" => Self::Bridge,
            "host" => Self::Host,
            "overlay" => Self::Overlay,
            "ipvlan" => Self::Ipvlan,
            "macvlan" => Self::Macvlan,
            "null" => Self::Null,
            "local" => Self::Local,
            _ => Self::Plugin,
        }
    }
}
