# Contributing

Thanks for helping with piqueld. The [developer guide](docs/dev/getting-started.md)
covers setting up the toolchain, running a development instance, and the
validation every change must pass. Everyone taking part follows the
[code of conduct](CODE_OF_CONDUCT.md).

Look for issues labelled
[`good first issue`](https://github.com/sourceorigin-dev/piqueld/labels/good%20first%20issue)
to start with. Before working on a larger change, open an issue to discuss it.

- Open pull requests as drafts, and mark them ready for review once the work is
  done. Drafts run only the quick CI jobs; marking a pull request ready runs the
  slow ones (Docker, Playwright, macOS), which it must pass before merging.
  Release builds (Nix, packaging, install) run after merging; see
  [release checks](docs/dev/validation.md#release-checks).
- Titles follow conventional commits, such as
  `feat(server): add docker swarm reconciliation`.
- Keep pull requests small and focused: one change each. Stack dependent
  ones, each on the last.
- A feature reaches every [surface](docs/dev/surfaces.md) it applies to: the
  manifest, the HTTP API, `piquelctl`, the dashboard, the daemon's
  configuration and the documentation.
- Update the documentation in the same pull request; see
  [changing the documentation](docs/dev/documentation.md).

Report security vulnerabilities privately; see [SECURITY.md](SECURITY.md).
Other questions go to [contact@piqueld.dev](mailto:contact@piqueld.dev).
