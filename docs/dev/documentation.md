# Changing the documentation

Start at the repository root. Edit a chapter in `docs/` and run
`just docs`. Open the matching page in `target/book` to check the
result. For a change to a generated page, edit its source first.

## Where pages go

Add new chapters to `docs/SUMMARY.md`. A file outside the table of
contents won't appear in the book. Keep instructions for running an
installation in `docs/user` and contributor workflows in `docs/dev`.
Use `book.toml` for mdBook settings.

| To change | Edit |
| --- | --- |
| CLI help and command reference | The clap definitions in `apps/piquelctl` |
| Manifest and daemon configuration references | Doc comments in `crates/piqueld-core/src/manifest` and `crates/piqueld-config` |
| Daemon settings | The `settings!` declaration in `crates/piqueld-core/src/settings` |
| Manual pages | Command help and the `manual.rs` files in `apps/piqueld/examples/generate_openapi` and `apps/piquelctl/examples/cli_reference` |

Run `just setup-typescript` once. Run `just generate` after an edit and
review the Markdown, schemas, API bindings and manual pages it changes.
Check freshness with `just openapi-check`. Read a rendered manual with
`man -l man/piqueld.8`. Mark new generated files in `.gitattributes`.

## Writing

The `docs` skill,
[`.agents/skills/docs/SKILL.md`](https://github.com/sourceorigin-dev/piqueld/blob/main/.agents/skills/docs/SKILL.md),
holds the writing rules: what each kind of documentation holds, the style,
the feature guides' outline, images and links. Read it before you write. It
is synced from the standard, so change it there, not here. This page adds
what is specific to piqueld:

- Describe a feature through the dashboard, `piquelctl`, then the manifest,
  in that order. Give each its own subsection, such as *In the dashboard*,
  *With piquelctl* and *In the manifest*, or, for a small change, its own
  sentence.
- Say whether a command runs on the host or on the reader's machine, and keep
  the connection the same across a page's examples.
- The generated reference pages leave examples to the guides and the pages
  they link to, such as `examples/piqueld.toml`.
- `just docs` fails on a bare `<name>` placeholder, which the book would
  render as an HTML tag.
- A test parses the `piquelctl` commands in Markdown files, and in the string
  literals and doc comments of `apps/` and `crates/`, with the real command
  tree. It leaves out the generated command reference and `tests` directories.
  In Markdown it reads only backticks and code blocks, so put commands there,
  and write a value the reader chooses as `<name>`. CI doesn't run the test for
  most guide-only changes until the merge queue, so run it yourself:
  `just test --package piquelctl --test documented_commands`.

## Offer alternative methods

Use consecutive third-level headings for ways to do the same task. Start
with **In the dashboard**, then **With piquelctl** and, when applicable,
**In the manifest** or **With the HTTP API**. For host configuration,
use **In the configuration file** followed by **On NixOS**. Put shared
checks under the next heading.

The book turns these groups into tabs. Left and Right move between methods.
Home and End select the first and last. Linking to a method's heading opens
that tab. The Markdown, printed book and pages without JavaScript show all
methods in order. Keep the headings even when the methods are short so
links and search results still reach them.

## Screenshots

The screenshot fixture creates temporary Git repositories. Its Git
commands, daemon and CLI ignore inherited `GIT_*` variables so a hook's
working tree and index stay separate from the examples.

1. Run `just setup-playwright` once.
2. Extend the guide's spec in `tests/playwright/screenshots`. Use the
   helpers in `docs.ts` to seed the same data and wait for the page to
   settle. Use `shoot` for a book image or `shootForSite` for the site.
3. Run `just docs-screenshots`. Inspect the changed files under
   `docs/images` and `apps/site`. Each image records a fingerprint of what
   its page draws, so a change it can't show, such as to a closed dialog or
   an unused style, leaves it as it is.
4. Reference the image from the guide, describe the result in its alt
   text and run `just docs-screenshots --update-snapshots=none` to check
   freshness without updating snapshots.

The fixture uses an in-memory engine and doesn't run the gateway.
A screenshot can confirm labels and layout. For deployment behavior,
use the [worktree instance](development.md).

## Links

The link check in `just docs` resolves a link to a repository file on `main`
against your checkout, so the file must exist on your branch, and it fails
links to any other branch or commit. It also finds the links a renamed heading
breaks.

## Building and checking

`nix develop` provides mdBook and lychee at the versions `flake.lock` pins.
Without Nix, install them with `cargo install --locked mdbook lychee`.

```console
just docs-serve   # serves the book on localhost:3000, rebuilding on every change
just docs         # builds the book into target/book and checks it
```

`just docs` fails on any mdBook warning, then checks with
[lychee](https://lychee.cli.rs/) every link and heading anchor in the built
book and in the repository's other Markdown files, such as `README.md`. It
works offline, so it doesn't check links to other websites; CI would otherwise
fail whenever one of them is down.

The `docs` CI job runs `just docs` on every pull request, drafts included,
because a change anywhere in the repository can break a link to it. It uses
`nix develop .#docs`, so CI and your shell run the same versions.

Every push to `main` publishes <https://docs.piqueld.dev/nightly/>. The root
serves the [stable release](publishing.md#check-the-published-editions). See
[publishing piqueld.dev](publishing.md). To read a branch's book as it would
be published, deploy it to a [preview](publishing.md#preview-a-branch).
