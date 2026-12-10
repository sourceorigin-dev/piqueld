# Agents

Let an AI agent, such as Claude Code, manage piqueld for you, with only the
access you give it, and see everything it did.

An agent is a credential that belongs to your account, like an
[API token](cli-and-tokens.md#create-an-api-token), made for an AI agent to
act with. Its access is limited in three ways:

- **It never holds what reaches too far.** Agents can't hold `admin`,
  `apps:exec` or `secrets:write`, nor any installation-wide permission other
  than `apps:create` and `system:read`. So no agent manages accounts, reads
  the audit trail, changes settings, runs commands in containers or sets
  secret values. See [permissions](permissions.md#application-permissions)
  for what each permission allows. These limits don't contain code: an
  agent that may both write and deploy an application deploys code of its
  choosing there, which can read that application's secrets.
- **It always expires**, after 30 days by default, and never later than the
  daemon's
  [`auth.max_agent_days`](../reference/daemon-settings.md#authmax_agent_days)
  allows.
- **It never exceeds your access.** Every request is limited by your
  account's current access, so lowering your access lowers your agents' too.

Like API tokens, agents can't create credentials or give anyone access, and
can't take actions that need a
[recent passkey sign-in](accounts.md#confirm-with-your-passkey). Every request
an agent makes is recorded in the [audit trail](../operations/audit.md) under
its own credential.

## Before you start

- You have [an account](../getting-started/first-account.md) with a passkey,
  and `piquelctl` is [signed in](cli-and-tokens.md#sign-piquelctl-in) to it.
  An API token or another agent can't create agents.
- You hold every permission you give an agent.
- The commands on this page run on your machine, with `PIQUELD_URL` set to
  the dashboard's address.

## Create an agent

### With piquelctl

```console
$ piquelctl agent create claude --preset developer --app blog
Warning: agents cannot hold secrets:write, apps:exec, so the agent gets the rest of the developer preset
pqd_7Hc2…

Connect Claude Code to piqueld with:
  claude mcp add --transport http piqueld https://piqueld.<tailnet>.ts.net/api/v1/mcp --header "Authorization: Bearer pqd_7Hc2…"
```

It prints the agent's token, then the command that
[connects Claude Code](#connect-claude-code-to-piqueld) with it. The token
isn't shown again: piqueld only keeps a hash of it.

- `--preset`, `--permission` and `--app` choose the agent's access, as in
  [give an account access](permissions.md#give-an-account-access). A preset's
  permissions that agents can't hold are left out, and the warning names
  them. An explicit `--permission` that agents can't hold is refused.
- `--days` sets its lifetime, 30 days by default.
- `--tailnet` accepts the token only from a tailnet user's devices or tagged
  devices, as for [tokens](cli-and-tokens.md#bind-a-token-to-tailnet-devices).

If you last signed in with your passkey more than 2 minutes ago, `piquelctl`
asks you to [confirm in a browser](cli-and-tokens.md#confirm-a-sensitive-action)
first. [`piquelctl agent create`](../reference/cli-commands.md#piquelctl-agent-create)
lists all its options.

## Connect Claude Code to piqueld

piqueld serves an MCP endpoint at `/api/v1/mcp` on the dashboard's address.
Run the command `agent create` printed, on the machine where you use Claude
Code:

```console
claude mcp add --transport http piqueld https://piqueld.<tailnet>.ts.net/api/v1/mcp --header "Authorization: Bearer pqd_7Hc2…"
```

Claude Code then reaches piqueld as the agent, with the agent's access.

## Change an agent's access

### With piquelctl

Replace an agent's grants by its ID, from `piquelctl agent list`:

```console
$ piquelctl agent grant 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40 --preset read-only --app blog
01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40 agent claude (expires at 2027-01-09 10:12:31Z)
  apps:read on blog
  logs:read on blog
  events:read on blog
```

It takes the same `--preset`, `--permission` and `--app` as `agent create`,
and prints the agent with its new access. Narrowing an agent's access takes
effect at once and never asks for a passkey. Giving it a permission it didn't
hold needs a recent passkey sign-in, as creating it does.

## Pause or resume an agent

Pausing an agent stops it at once, without losing it: piqueld refuses its
requests until you resume it, and ends its open streams, such as logs it was
following.

### With piquelctl

```console
$ piquelctl agent pause 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40
Info: paused agent 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40
$ piquelctl agent resume 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40
Info: resumed agent 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40
```

`piquelctl agent list` shows your agents, with `paused` next to the paused
ones:

```console
$ piquelctl agent list
01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40 agent claude (paused, expires at 2027-01-09 10:12:31Z)
  apps:read on blog
  logs:read on blog
  events:read on blog
```

`piquelctl agent show <id>` shows one. With `accounts:manage`,
`agent list --user <account>` lists another account's agents.

## See what an agent did

### With piquelctl

```console
$ piquelctl agent activity 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40
2026-12-10 10:20:04Z  allowed  202 POST /api/v1/environments/{id}/deploy on environment env-01a16b1282cf755287920502b5793cd2 of app-01a16b1282cf755287920502b5793cd1  alice via agent  100.101.102.103
2026-12-10 10:19:58Z  denied  401 GET /api/v1/applications  alice via agent  100.101.102.103
```

Each line is one request, newest first, as
[`piquelctl audit`](../operations/audit.md) prints it: when, its outcome and
status, what it did and on what, and from where. Requests refused while the
agent was paused are listed too, as `denied` with status 401. `--limit` and `--cursor` page through older
requests. Your own agents' requests need no `audit:read`.

## Revoke an agent

Revoking an agent can't be undone: its token stops working for good.

### With piquelctl

```console
$ piquelctl agent revoke 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40
Info: revoked agent 01a16b4f-0c2d-7a4e-9b5f-3d8e6a1c2b40 and what it issued
```

As with [revoking a token](cli-and-tokens.md#revoke-a-token), it also revokes
what was issued through the agent; agents can't issue credentials, so that is
usually nothing.

## Troubleshooting

- **An agent's requests are refused with `agent_paused`.** The agent is
  paused. [Resume it](#pause-or-resume-an-agent).
- **"agent lifetime exceeds this installation's auth.max_agent_days".** Pass a
  `--days` within the daemon's
  [`auth.max_agent_days`](../reference/daemon-settings.md#authmax_agent_days).
  The limit also applies to the default 30 days.
- **"agents cannot hold `apps:exec`"**, or another permission. Agents never
  hold it: leave out that `--permission`.
- **"the selection grants nothing agents can hold".** The preset you chose,
  such as `admin`, has no permission agents can hold. Choose another
  `--preset`, or give permissions with `--permission`.
- **A command fails with `reauthentication_required`.** Creating an agent,
  and widening its access, need a
  [recent passkey sign-in](cli-and-tokens.md#confirm-a-sensitive-action). Run
  it again without `--noninteractive` and confirm in a browser.
- **An agent is refused with `permission_denied` for something it was
  granted.** Your own account no longer holds that access, and agents never
  exceed it.
