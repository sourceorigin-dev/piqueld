# Find your version of the guide

Match the book to the daemon before copying a setting or command. A newer
book can describe a button your installation doesn't have.

## Check the running version

Open **Overview** and look at **Daemon**. If you use the CLI, run
`piquelctl status` on a machine connected to this installation. Read the
daemon version on the first line. The CLI's own version can differ.

## Choose an edition

- **Stable** at [docs.piqueld.dev](https://docs.piqueld.dev/) is the
  default. Check the version at the top of the page.
- **Numbered editions** start at [0.2.0](https://docs.piqueld.dev/v0.2.0/).
  Search within your edition for its commands, settings and screenshots.
  For 0.1.0, select the `v0.1.0` tag in the
  [repository](https://github.com/sourceorigin-dev/piqueld) and open
  `docs/SUMMARY.md`.
- **[Nightly](https://docs.piqueld.dev/nightly/)** follows the deployed
  commit of `main`. It can include changes newer than your nightly build.
  For an exact match, open the repository at the commit shown by
  `piquelctl status` and read its `docs/` directory.

## Share the guide with an agent

Give the agent the `llms.txt` link for your edition. The index links to
each chapter in Markdown. Use [Stable](https://docs.piqueld.dev/llms.txt),
[Nightly](https://docs.piqueld.dev/nightly/llms.txt) or the index under
your version, such as [0.2.0](https://docs.piqueld.dev/v0.2.0/llms.txt).

## Where dashboard links go

When the dashboard knows the running daemon's build, a stable release
opens its numbered edition and a nightly build opens **Nightly**. Changing
the [update channel](../operations/updates.md#choose-a-channel) doesn't
switch the guide until you install a different build.

Setup pages, older dashboards and builds without a channel stamp can open
the stable home edition instead. This includes Nix packages, even if your
flake follows nightly. Check the version at the top of the page.

## If a page is missing

**Page or version unavailable** can mean the release has shipped before
its book was published. Check the editions listed on the
[stable home page](https://docs.piqueld.dev/). If yours is there, open
it and search within that book. A page may have moved or the feature
may have arrived later.

If your release isn't listed yet, open its tag in the
[repository](https://github.com/sourceorigin-dev/piqueld) and look for
`docs/SUMMARY.md`. For CLI options, use the matching binary's
`piquelctl --help`. A newer stable release can change the manifest or API.
