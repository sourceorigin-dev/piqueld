//! Where piqueld finds the Tailscale programs a node it starts runs.

use piqueld_core::api::TailscaleProgram;
use std::{ffi::OsString, fs, os::unix::fs::PermissionsExt as _};

/// The directories searched for the Tailscale programs, as `PATH` lists them.
#[derive(Clone, Debug)]
pub struct ProgramPath(OsString);

impl ProgramPath {
    /// The daemon's own `PATH`, which the node's programs run from.
    #[must_use]
    pub fn from_env() -> Self {
        Self(std::env::var_os("PATH").unwrap_or_default())
    }

    /// Searches `path`, a `PATH`-style list of directories, instead.
    #[must_use]
    pub const fn new(path: OsString) -> Self {
        Self(path)
    }

    /// The first Tailscale program no directory holds as an executable file,
    /// or `None` when every one is there.
    #[must_use]
    pub fn missing(&self) -> Option<TailscaleProgram> {
        TailscaleProgram::ALL.into_iter().find(|program| {
            !std::env::split_paths(&self.0).any(|dir| {
                fs::metadata(dir.join(program.as_str())).is_ok_and(|metadata| {
                    metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
                })
            })
        })
    }
}
