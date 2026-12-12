//! The programs piqueld needs to start a dedicated tailnet node.

use piqueld_core::api::TailscaleProgram;
use rustix::fs::{Access, AtFlags, CWD, accessat};
use std::ffi::OsString;

/// A program piqueld needs to connect the node.
#[derive(Debug, thiserror::Error)]
#[error("piqueld can't run {0} on its PATH. {install}", install = TailscaleProgram::INSTALL)]
pub struct MissingProgram(pub TailscaleProgram);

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

    /// The first program piqueld cannot execute, or `None` if it can run both.
    #[must_use]
    pub fn missing(&self) -> Option<TailscaleProgram> {
        TailscaleProgram::ALL.into_iter().find(|program| {
            !std::env::split_paths(&self.0).any(|dir| {
                let path = dir.join(program.as_str());
                path.is_file() && accessat(CWD, path, Access::EXEC_OK, AtFlags::EACCESS).is_ok()
            })
        })
    }
}
