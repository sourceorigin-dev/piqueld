# Creating your account

Create the first administrator account, then sign `piquelctl` in with it.

You sign in with a passkey instead of a password. Your phone, laptop, password
manager or security key keeps it, so there's nothing to choose, remember or
leak.

## Before you start

- piqueld is [installed](install.md).
- Your browser can create passkeys: a device with a PIN or biometrics, a
  password manager with passkey support, or a security key.

## Set up piqueld and create the first account

1. On the piqueld host, start setup:

   ```console
   piquelctl setup
   ```

   It prints a link such as `http://localhost:7845/dashboard/auth#invite=…` or
   `https://piqueld.<tailnet>.ts.net/dashboard/auth#invite=…`. Add `--open` to
   also open it in the host's browser. Only root and members of the `piqueld`
   group can get the link, because it's only served on the host's socket.
   The install script runs this command for you at the end.

   A link to `localhost` is at piqueld's localhost listener, on
   `server.port`, and comes with the command that forwards that port. On
   another computer, such as the one you reached the host from over SSH, run
   the command it printed first, then open the link there. For the default
   port, 7845, it is:

   ```console
   ssh -L 7845:localhost:7845 <host>
   ```

   Replace `<host>` with the address you reach the host at over SSH.

   If nothing serves the dashboard yet, `piquelctl setup` prints no link and
   says how to serve one instead. That happens when its address is on
   `localhost` and `server.listen_mode` is `off`, the default on NixOS: turn
   on the [localhost listener](install.md#localhost) or a
   [tailnet node](install.md#piquelds-own-tailnet-node), restart piqueld, and run it again.

2. Open the link in your browser. It starts a short-lived setup session and opens
   onboarding, which walks through five steps before creating your passkey.
   Anything already set in the configuration file (`[tailscale]`,
   `[[dns.providers]]`, the ingress switches, `[auth] public_url` or `ingress.mcp_hostname`) is
   pinned and shown as done:

   - **Tailscale (optional):** choose a node name and select **Connect
     Tailscale**, or select **Skip for now**.

     ![The Tailscale step of onboarding, with the node name piqueld](../../images/getting-started/onboarding-tailscale.png)

     Then select **Log in to Tailscale**, which opens in a new tab, and
     approve the device there.

     ![The Tailscale step waiting for its login, with a Log in to Tailscale button](../../images/getting-started/onboarding-tailscale-login.png)

     Onboarding waits until the node is running with HTTPS, then shows its
     address. Select **Continue**.

     ![The Tailscale step once connected: the node's address and its Running state](../../images/getting-started/onboarding-tailscale-connected.png)

   - **DNS providers (optional):** select **Add provider** to add Cloudflare
     or OVH accounts for wildcard certificates and automatic route DNS
     records, or select **Skip for now**.

     ![The DNS providers step of onboarding, with no providers added yet](../../images/getting-started/onboarding-dns.png)

   - **Routes (optional):** select **Skip for now** to leave the gateway off
     on a fresh installation. To publish HTTP and HTTPS on the host, select
     **Ports 80 and 443**, then **Open ports 80 and 443**. To keep those
     ports closed, select [Cloudflare Tunnel](../networking/cloudflare.md#create-the-tunnel).
     Choose a Cloudflare DNS provider and account, then **Create and connect
     tunnel**. The token needs **Cloudflare Tunnel Edit** on that account.
     Use **Add a DNS provider** to go back if you skipped the DNS step.

     ![Routes with neither public option selected and private routes waiting for the gateway](../../images/getting-started/onboarding-routes.png)

     For private domains, select **Enable private routes** and follow
     **Log in the apps node** if prompted. This adds a separate device to
     your tailnet, and works with or without public routes. Changes apply
     immediately. **Turn off private routes** stops that node, and **Turn off
     public routes** stops public routes and closes the ports, each leaving
     the other running. After setup, use [Settings](../networking/routes.md#enable-the-gateway).

   - **Dashboard address:** keep the current address, or switch to the tailnet
     address once Tailscale is running. With public routes on, under **Hosted AI agents** you can
     also enter an **MCP hostname**, such as `mcp.example.com`, for agents
     that connect over the internet, such as Claude on claude.ai; see
     [connecting agents](../networking/mcp.md).

     ![The Dashboard address step, with the Tailscale address chosen and the MCP hostname mcp.example.com](../../images/getting-started/onboarding-address.png)

     To use your own domain on the tailnet, select **Custom domain**.
     **Add a DNS provider** takes you back to DNS. **Set up private routes**
     takes you to Routes. The option becomes available once you have a
     provider and the apps node is connected.

     Enter a **Dashboard hostname** such as `dashboard.example.com` in a
     zone your provider knows. If you manage DNS yourself, point its A and
     AAAA records at the apps node addresses shown here. Otherwise piqueld
     creates the records. Stay connected to your tailnet while piqueld
     obtains a certificate and restarts.

     ![Custom domain selected with a private dashboard hostname](../../images/getting-started/onboarding-domain.png)

     Changing either address turns **Continue** into **Save and restart**, which
     saves it and restarts piqueld. Your browser waits, then opens the
     dashboard address with a fresh onboarding link once it responds.

     ![Onboarding waiting for piqueld to restart at its tailnet address](../../images/getting-started/onboarding-restarting.png)

     If the new address never comes up, move the dashboard back to localhost;
     see [troubleshooting](#troubleshooting).

   - **Create your account:** choose a **Username**, optionally a display name,
     and keep `My passkey` or name the device under **Passkey name** (such as
     `Laptop`).

     ![The "Create your account" step of onboarding, with the username alice, the display name Alice, and the passkey name Laptop](../../images/getting-started/create-account.png)

3. Select **Create account with a passkey**, and save the passkey when your
   browser asks.

Onboarding then shows **You're all set**, signed in, with what you can do
next:

- **Sign in from your terminal:** the `piquelctl login` command for the
  dashboard's address, which [sign piquelctl in](#sign-piquelctl-in) explains.
- **Connect an AI agent:** **Connect an agent** opens the dashboard's
  [new agent](../accounts/agents.md#create-an-agent) page.
- **Deploy your first application:** **Open applications** opens the
  **Applications** page; see [deploy your first application](first-app.md).

![Onboarding's "You're all set" page, suggesting to sign piquelctl in, connect an AI agent, and deploy a first application](../../images/getting-started/next-steps.png)

Select **Go to the dashboard** to open it. Your account has `admin` on every
application.
The setup session and link end once the first account exists, and setup is
closed for good. Invite other people from the dashboard's **Accounts** page or
with `piquelctl account invite`; see
[invite someone](../accounts/accounts.md#invite-someone).

To sign in later, open the dashboard and select **Sign in with a passkey**.
You don't need to type your username.

## Choose the dashboard address from the terminal

Instead of choosing the dashboard's address in onboarding, you can have
`piquelctl setup` take the steps to it from the host, then print the setup
link at that address. Run these as root or piqueld's user, such as with `sudo`.

- **Your tailnet:** connect piqueld's own tailnet node, named `piqueld`
  unless you name it, and move the dashboard to its HTTPS address. If
  piqueld already has a tailnet node, setup keeps it and its name:

  ```console
  sudo piquelctl setup --tailscale
  ```

- **Your own domain on the tailnet:** serve the dashboard at a hostname in a
  [DNS provider's](../networking/dns-records.md) zone through the private gateway:

  ```console
  sudo piquelctl setup --domain dashboard.example.com
  ```

  Setup turns private traffic on, which adds the apps node to your tailnet
  for you to approve. It never turns public traffic on.

- **Localhost:** move the dashboard back to the localhost listener, such as
  when the address you chose never came up:

  ```console
  sudo piquelctl setup --localhost
  ```

The command prints each step as it goes. When a node needs approving, it
warns with the Tailscale login URL: open it, sign in, and approve the
device. The command waits for that, and for piqueld to restart at the new
address, up to `--wait-timeout` (15 minutes by default). It then prints the
setup link. Open it at that address and create your account as above.

To see the steps without taking any:

```console
sudo piquelctl setup status --tailscale
```

Each step is `ready`, `pending` or `blocked`, with what to do next. A setting
the configuration file sets, such as `[tailscale]` or `[[dns.providers]]`,
counts as done when it serves the address, and blocks the step with the
setting to change when it doesn't.

To stop instead of waiting, add `--no-wait`. Continue later with the same
address:

```console
sudo piquelctl setup resume --tailscale
```

`resume` works out where setup stands from piqueld's state, so it also picks
up steps taken in onboarding. Without an address, it keeps the dashboard
where it is.
Add `--json` to any of these commands for a machine-readable result.

## Set up with an AI agent

An AI agent running on the host, such as Claude Code, can take these steps
for you through `piquelctl setup mcp`, a local MCP server on stdin and
stdout. It reaches piqueld over the daemon's socket as the host operator,
so it works before any account exists and needs no token. Register it in the
agent's client as a stdio server run as root or piqueld's user:

```console
claude mcp add piqueld-setup -- sudo piquelctl setup mcp
```

The client starts the command without a terminal, where `sudo` can't ask
for a password: let `sudo` run `piquelctl setup mcp` without one
(`NOPASSWD` in sudoers), or run the client itself as piqueld's user and
register `piquelctl setup mcp` without `sudo`.

The server offers two tools, `setup_plan` and `setup_advance`, which show and
take the same steps as `piquelctl setup status` and `piquelctl setup resume`.
Each answer names the next action, `advance`, `wait`, `restart`, `blocked` or
`account`, with guidance for the agent. piqueld decides what each step may
change, as it does for the commands: settings the configuration file sets
stay as they are, and the agent can only ask you to change them.

Some steps stay with you, and the agent asks you to take them:

- **Approving a tailnet device.** The agent never sees the Tailscale login
  link. Run `sudo piquelctl setup status` with the same address, such as
  `--tailscale`, open the link it prints, and approve the device.
- **Creating the first account.** The agent never sees the setup link. Run
  `sudo piquelctl setup`, open the link, and register your passkey as above.

While piqueld restarts at a new address, the tools say so and the agent
waits for it. Once the first account exists, the tools say setup is done and
`piquelctl setup mcp` refuses to start: from then on, connect agents to the
[MCP endpoint](../accounts/agents.md) with an agent your account creates.
You can remove the server from the client, such as with
`claude mcp remove piqueld-setup`.

## Sign piquelctl in

On the host, `piquelctl` connects to the daemon's socket. Root doesn't need to
sign in there: `sudo piquelctl` acts as the
[host operator](../accounts/recovery.md#the-host-operator). Members of
the `piqueld` group sign in as themselves.

On another machine, first tell `piquelctl` the dashboard's address, in the
shell you'll run the following commands in:

```console
export PIQUELD_URL=https://piqueld.<tailnet>.ts.net
```

With the [localhost option](install.md#localhost), keep the SSH tunnel open and
use `http://localhost:7845`. To keep the address for good, save it as a
[connection profile](../reference/cli.md#connection-profiles).

1. Start the login:

   ```console
   piquelctl login
   ```

   It prints a link, a code, and where the daemon sees the request coming
   from: your machine's network address, or the daemon's local Unix socket on
   the host.

2. Open the link and sign in. The link carries the code, so the page shows
   the login request straight away.

3. Check that the code and **Requested from** match what your terminal
   printed, then select **Approve CLI login**. Creating your account with the
   setup link doesn't count as signing in with your passkey, so the
   dashboard first asks you to
   [confirm with your passkey](../accounts/accounts.md#confirm-with-your-passkey),
   as it does for your first invitation or token.

Check who you're signed in as:

```console
piquelctl whoami
```

Next, [deploy your first application](first-app.md).

## Troubleshooting

- **`piquelctl setup` says setup is done.** An account exists already. If
  nobody can sign in with it any more, see
  [recovering administrator access](../accounts/recovery.md#no-administrator-can-sign-in).
- **`piquelctl setup` says piqueld serves no browser address.**
  `server.listen_mode` is `off`, so nothing serves the localhost address. Set
  it to `localhost`, or configure `[tailscale]`, then restart piqueld; see
  [choose how to reach the dashboard](install.md#choose-how-to-reach-the-dashboard).
  piqueld never turns the listener on by itself.
- **The dashboard's new address never comes up.** Before the first account
  exists, move the dashboard back to the localhost listener from the host:

  ```console
  sudo piquelctl setup --localhost
  ```

  piqueld rotates the setup link, restarts at `http://localhost:<port>`, and
  the command prints the new link once it is back. It needs
  `server.listen_mode = "localhost"`, and is refused when the configuration
  file sets `auth.public_url` to another address. Once the first account
  exists, it says setup is done. To see which step the address you chose is
  stuck at, run `sudo piquelctl setup status` with that address, such as
  `--tailscale`. When `piquelctl setup` warns that piqueld doesn't serve the
  address yet, its tailnet node or private gateway isn't running: wait for
  it, or move back. If private traffic can't serve the chosen custom domain
  at all, piqueld forgets it, starts at its default address, and logs why.
- **Your setup session expired, or piqueld restarted.** Run `piquelctl setup`
  again and open the link it prints. The link keeps working until the
  first account exists or the dashboard's address changes.
- **The browser won't create or use the passkey.** Passkeys need HTTPS, or
  `localhost`, and only work at the address they were created on: the one you
  [chose when installing piqueld](install.md#choose-how-to-reach-the-dashboard).
  Open the dashboard at exactly that address.
- **You can't run `piquelctl` on the host.** The daemon also writes the setup
  link to the file `setup-link` in its data directory, `/var/lib/piqueld` by
  default. Only root and the daemon's user can read it.
- **piqueld won't start, and its error says `read setup link`.** The daemon
  can't read the existing `setup-link` file, so it stops rather than replace
  the link. Check that the file is a regular file the daemon's user can read.
