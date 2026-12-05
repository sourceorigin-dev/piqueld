---
name: piqueld-dev
description: >
  Start, wait for, inspect, or stop this worktree's isolated piqueld
  development instance (`just dev`), and find its localhost URL for the T3
  Code browser preview. Use before manually testing any daemon, CLI, or
  dashboard change, when asked to "run", "start", or "launch" piqueld, or after
  an edit to wait for the rebuilt daemon.
---

# Run the development instance

Every worktree has its own instance, with its own configuration, data, port
and Docker engine. Read `docs/dev/development.md` first: it describes the
instance, its commands, its log files and how to sign in. This skill says how
an agent drives it.

## Start and wait

```sh
just dev start
```

The first build can take several minutes: run it as a background command
rather than polling. It prints `ready: <url>/dashboard/`, or fails with the
compiler's output or the daemon's startup error. Fix the error and save: the
instance rebuilds.

## Iterate

After each edit, run `just dev wait` before testing, then reload the preview
with `preview_navigate`.

## Use it

- **Browser:** open the printed URL in the preview, never `localhost` or
  `127.0.0.1` (the guide's *Browser*). When this machine is not the user's,
  tell them to forward the port, as *From another machine* says.
- **CLI:** `just ctl <args>`, never bare `piquelctl`.
- **Signing in:** run `just ctl sign-in-link` and open its link in the
  preview. To test account features, such as passkeys, tokens, invitations,
  enrollment links or CLI login approval, open the link from
  `just ctl setup-link` and ask the user to register a passkey: agents can't
  create passkeys.
- **Logs and Docker:** `just dev status` prints the log files and the
  instance's Docker socket. Pass `-H unix://<socket>` to `docker`, never the
  default socket.
- Give the user the dashboard URL, and the setup link when there is one, in
  chat, so they can open it without a terminal.

## Stop

`just dev stop` stops the instance. Leave it running at the end of a task if
the user is likely to keep testing, and say so in your summary: T3 Code stops
it when the thread settles. Run `just dev clean`, which deletes the instance's
data, engine and images, only when the user asks.
