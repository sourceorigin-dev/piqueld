//! `cargo metadata`, reduced to what xtask reads of the workspace's crates.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::Deserialize;

use crate::Workspace;

/// The workspace's crates, as `cargo metadata --no-deps` lists them.
#[derive(Deserialize)]
pub(crate) struct Metadata {
    /// Every workspace crate.
    pub packages: Vec<Package>,
}

/// A workspace crate.
#[derive(Deserialize)]
pub(crate) struct Package {
    /// The crate's name.
    pub name: String,
    /// The path of its Cargo.toml.
    pub manifest_path: PathBuf,
    /// Of every kind: normal, development and build.
    pub dependencies: Vec<Dependency>,
    /// Its libraries, binaries, tests, examples and benchmarks.
    pub targets: Vec<Target>,
}

/// A crate a package depends on, named as its package is.
#[derive(Deserialize)]
pub(crate) struct Dependency {
    /// The crate's name.
    pub name: String,
}

/// A package's library, binary, test, example, benchmark or build script.
#[derive(Deserialize)]
pub(crate) struct Target {
    /// Such as `lib`, `rlib`, `bin` or `test`.
    pub kind: Vec<TargetKind>,
}

/// What a target builds, as `cargo metadata` names it.
#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum TargetKind {
    /// A library with the compiler's default crate type.
    Lib,
    /// A Rust static library.
    Rlib,
    /// A Rust dynamic library.
    Dylib,
    /// A C-compatible dynamic library.
    Cdylib,
    /// A C-compatible static library.
    Staticlib,
    /// A procedural macro.
    ProcMacro,
    /// A binary.
    Bin,
    /// An example.
    Example,
    /// An integration test.
    Test,
    /// A benchmark.
    Bench,
    /// A build script.
    CustomBuild,
}

impl TargetKind {
    /// Whether the target is a library of any crate type.
    const fn is_library(self) -> bool {
        match self {
            Self::Lib
            | Self::Rlib
            | Self::Dylib
            | Self::Cdylib
            | Self::Staticlib
            | Self::ProcMacro => true,
            Self::Bin | Self::Example | Self::Test | Self::Bench | Self::CustomBuild => false,
        }
    }
}

impl Workspace {
    /// Runs `cargo metadata` for the workspace's crates.
    pub(crate) fn metadata(&self) -> Result<Metadata> {
        self.cargo_json(&["metadata", "--locked", "--no-deps", "--format-version", "1"])
    }
}

impl Metadata {
    /// The crate whose directory holds `file`, an absolute path: the deepest,
    /// since a crate's directory may contain another's.
    pub(crate) fn package_of(&self, file: &Path) -> Option<&Package> {
        self.packages
            .iter()
            .filter_map(|package| Some((package, package.manifest_path.parent()?)))
            .filter(|(_, dir)| file.starts_with(dir))
            .max_by_key(|(_, dir)| dir.components().count())
            .map(|(package, _)| package)
    }
}

impl Package {
    /// Whether the crate has a library, which doc tests need.
    pub(crate) fn has_library(&self) -> bool {
        self.targets
            .iter()
            .flat_map(|target| &target.kind)
            .any(|kind| kind.is_library())
    }
}
