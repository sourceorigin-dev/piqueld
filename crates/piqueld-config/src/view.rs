//! The read-only view of the host's settings the dashboard shows. Daemon
//! settings, which the API changes, are reported by the store instead.
use super::DaemonConfig;
use piqueld_core::api::HostConfiguration;
use std::collections::BTreeMap;

/// One group of the view: setting names and their display values.
type Group = BTreeMap<String, String>;

/// Builds a group from `(setting, value)` pairs.
fn group<const N: usize>(settings: [(&str, String); N]) -> Group {
    settings
        .into_iter()
        .map(|(setting, value)| (setting.to_owned(), value))
        .collect()
}

impl DaemonConfig {
    /// Returns the settings only the configuration file changes, grouped by
    /// section as display strings, e.g. `Server` -> `HTTP port` -> `7845`.
    /// `settings` is empty, for the caller to fill with the daemon settings.
    #[must_use]
    pub fn view(&self) -> HostConfiguration {
        let server = &self.server;
        let allowed_hosts = match server.allowed_hosts.as_slice() {
            [] => "none".into(),
            hosts => hosts.join(", "),
        };
        HostConfiguration {
            groups: BTreeMap::from([
                (
                    "Server".into(),
                    group([
                        ("Data directory", server.data_dir.display().to_string()),
                        ("Database", server.database_path().display().to_string()),
                        ("API socket", server.socket_path().display().to_string()),
                        ("HTTP listen mode", server.listen_mode.to_string()),
                        ("HTTP port", server.port.to_string()),
                        ("Allowed hosts", allowed_hosts),
                    ]),
                ),
                (
                    "Docker".into(),
                    group([
                        ("Socket", self.docker.socket.display().to_string()),
                        (
                            "Initialize Swarm",
                            self.docker.auto_initialize_swarm.to_string(),
                        ),
                        (
                            "Swarm address",
                            self.docker
                                .swarm_address
                                .map_or_else(|| "none".into(), |address| address.to_string()),
                        ),
                    ]),
                ),
                (
                    "Tailscale".into(),
                    group([(
                        "Dashboard node HTTPS port",
                        self.tailscale.https_port.to_string(),
                    )]),
                ),
                (
                    "Updates".into(),
                    group([("Feeds", self.updates.feed_url.clone())]),
                ),
            ]),
            settings: Vec::new(),
        }
    }
}
