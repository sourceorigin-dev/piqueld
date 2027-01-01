//! The path filters in `.github/filters.yml`, matched as CI's `changes` job
//! matches them with dorny/paths-filter.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use globset::{Glob, GlobBuilder, GlobSet, GlobSetBuilder};
use yaml_rust2::{Yaml, YamlLoader};

named_enum! {
    /// A filter in `.github/filters.yml`, named as the file and the `changes`
    /// job's outputs name it. The file names exactly these, so a filter added
    /// there is added here too, and to the jobs it starts in `ci.rs`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    pub(super) enum Filter {
        /// Workspace-wide inputs, which run everything.
        Workspace => "workspace",
        /// The crates the CLI and dashboard build too.
        Crates => "crates",
        /// Every crate, the daemon's own included.
        Daemon => "daemon",
        /// The apps but the mobile one.
        Apps => "apps",
        /// Every Rust input.
        Rust => "rust",
        /// Inputs of the dependency audit: manifests and `deny.toml`.
        Deny => "deny",
        /// The workflows and the shell scripts.
        Scripts => "scripts",
        /// The dashboard's inputs.
        Ui => "ui",
        /// The CLI's inputs.
        Cli => "cli",
        /// The Docker integration tests' inputs.
        Docker => "docker",
        /// The Playwright suite's inputs.
        Playwright => "playwright",
        /// The TypeScript workspace's inputs.
        Typescript => "typescript",
        /// The iOS app and the contracts it bundles.
        Mobile => "mobile",
        /// The flake's inputs.
        Nix => "nix",
    }
}

/// The filters of `.github/filters.yml`, each compiled to the globs it lists.
#[derive(Debug)]
pub(super) struct Filters(BTreeMap<Filter, GlobSet>);

impl Filters {
    /// Where the filters live, from the workspace root.
    pub(super) const PATH: &str = ".github/filters.yml";

    /// Reads and parses the filters file under the workspace root `root`.
    pub(super) fn load(root: &Path) -> Result<Self> {
        let path = root.join(Self::PATH);
        let yaml =
            std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        Self::parse(&yaml).with_context(|| format!("parse {}", Self::PATH))
    }

    /// Parses filters as paths-filter does: a map from each filter's name to
    /// a glob or a list of them, where a list may hold another, as a YAML
    /// alias to another filter does.
    pub(super) fn parse(yaml: &str) -> Result<Self> {
        let documents = YamlLoader::load_from_str(yaml)?;
        let Some(Yaml::Hash(entries)) = documents.first() else {
            bail!("expected a map of filters");
        };
        let mut filters = BTreeMap::new();
        for (name, item) in entries {
            let name = name.as_str().context("a filter's name is not a string")?;
            let filter = Filter::ALL.into_iter().find(|filter| filter.name() == name);
            let filter = filter.with_context(|| {
                format!(
                    "unknown filter `{name}`: add it to `Filter` in \
                     tools/xtask/src/check_changed/filters.rs, and to the jobs it starts"
                )
            })?;
            let mut globs = GlobSetBuilder::new();
            Self::add_globs(item, &mut globs).with_context(|| format!("filter `{name}`"))?;
            filters.insert(filter, globs.build()?);
        }
        if let Some(missing) = Filter::ALL
            .into_iter()
            .find(|filter| !filters.contains_key(filter))
        {
            bail!("no filter `{missing}`: remove it from `Filter` and the jobs it starts");
        }
        Ok(Self(filters))
    }

    /// Adds the globs `item` lists, flattening nested lists.
    fn add_globs(item: &Yaml, globs: &mut GlobSetBuilder) -> Result<()> {
        match item {
            Yaml::String(pattern) => {
                globs.add(Self::glob(pattern)?);
            }
            Yaml::Array(items) => {
                for item in items {
                    Self::add_globs(item, globs)?;
                }
            }
            other => bail!("expected a glob or a list of them, found {other:?}"),
        }
        Ok(())
    }

    /// Compiles `pattern` as paths-filter does, with picomatch's `dot: true`:
    /// `*` matches within a path segment and `**` across them, and both match
    /// dotfiles. picomatch also matches a directory itself against `dir/**`,
    /// which is moot here: git lists only files.
    fn glob(pattern: &str) -> Result<Glob> {
        ensure!(
            !pattern.starts_with('!'),
            "negated pattern `{pattern}`: check-changed doesn't support them"
        );
        GlobBuilder::new(pattern)
            .literal_separator(true)
            .build()
            .with_context(|| format!("glob `{pattern}`"))
    }

    /// Whether `path`, relative to the workspace root, matches `filter`.
    pub(super) fn matches(&self, filter: Filter, path: &str) -> bool {
        self.0
            .get(&filter)
            .is_some_and(|globs| globs.is_match(path))
    }

    /// The filters any of `paths` matches.
    pub(super) fn matching(&self, paths: &BTreeSet<String>) -> BTreeSet<Filter> {
        self.0
            .keys()
            .copied()
            .filter(|&filter| paths.iter().any(|path| self.matches(filter, path)))
            .collect()
    }
}
