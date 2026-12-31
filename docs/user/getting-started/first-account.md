# Creating your account

Use the setup link to choose where you'll open the dashboard and register
the first administrator's passkey. Once you're in, you can deploy from the
browser. [Signing in from a terminal](#sign-piquelctl-in) is optional.

If someone invited you to an existing installation, open your invitation
instead. If you've lost access, [recover your account](../accounts/recovery.md).

## Before you start

- piqueld is [installed](install.md).
- Your browser can create passkeys: a device with a PIN or biometrics, a
  password manager with passkey support, or a security key.

## Set up piqueld and create the first account

Keep the link private. Anyone with it can create the first administrator.

1. If the installer printed a setup link, use it. Otherwise, run this on
   the server as root or a member of the `piqueld` group.

   ```console
   piquelctl setup
   ```

   It prints a link such as `http://localhost:7845/dashboard/auth#invite=…` or
   `https://piqueld.<tailnet>.ts.net/dashboard/auth#invite=…`. Add `--open` to
   also open it in the host's browser: the command then waits up to a minute
   for the browser to open the link, and warns you to open it yourself if
   that fails. On a host without `xdg-open`, or `open` on macOS, it prints the
   link, then exits with an error: open the link yourself.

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
   onboarding, which asks **Where will you open piqueld?** Your passkey only
   works at the address you create it on, so pick the one you will keep
   using:

   - **No domain:** piqueld's localhost listener, such as
     `http://localhost:7845`, on the host or through the SSH port forward.
   - **Your tailnet:** piqueld's own [tailnet node](../networking/tailscale.md),
     at `https://<node>.<tailnet>.ts.net`. Keep or change its **Node name**,
     `piqueld` by default. A node that is connected already keeps its name.
   - **Your own domain:** a **Dashboard hostname** such as
     `dashboard.example.com`, served privately on your tailnet through the
     [private gateway](../networking/private-routes.md). It needs a
     Cloudflare or OVH account for the hostname's zone.

   ![Onboarding asking where to open piqueld, with Your tailnet selected and the node name piqueld](../../images/getting-started/onboarding-address.png)

   Select **Continue**. Onboarding shows **Open piqueld at** the address,
   and each step piqueld still needs to get there, ready, pending or
   blocked. It works the steps out from piqueld's configuration and state,
   so anything already set up, in the configuration file or by
   `piquelctl setup`, shows as ready and is skipped. If the configuration
   file sets the dashboard's address (`[auth] public_url` or
   `ingress.private.dashboard_hostname`), or an earlier `piquelctl setup`
   saved one, onboarding skips the question and goes straight to that
   address. Onboarding never turns public traffic on.

3. Follow the pending steps for the address you chose. With **No domain**,
   keep the port forward open if you use one. If **Create your account**
   is already visible, skip to step 5.

   For **Your tailnet**:

   1. Select **Connect Tailscale**.

      ![The steps to the tailnet address, with the Connect Tailscale button](../../images/getting-started/onboarding-tailscale.png)

   2. Select **Approve in Tailscale**, which opens in a new tab, then sign
      in and approve the device there. Onboarding waits until the node
      runs with HTTPS.

      ![The tailnet node waiting for its approval, with an Approve in Tailscale button](../../images/getting-started/onboarding-tailscale-login.png)

   For **Your own domain**, enter the account under **Add a DNS provider**.
   Select **Save provider** to check the credentials and save the account.
   If the check fails, fix the problem and select **Save provider** again.
   **Check again** checks only saved providers and those in the configuration
   file. It keeps your entries if no provider is set up yet.

   Select **Turn on private routes** to add a separate device to your
   tailnet, the apps node. Approve it the same way. If your provider
   doesn't manage the hostname's records, point them at the apps node
   addresses shown.

   If the gateway or apps node fails, **Private routes** shows what went
   wrong. Leave the page open while you fix it. Onboarding checks again
   automatically and keeps your hostname.

   ![The steps to dashboard.example.com, waiting for a DNS provider, with its form](../../images/getting-started/onboarding-domain.png)

   A step the configuration file blocks names the setting to change, such
   as `ingress.private`. Change it and restart piqueld. This ends the setup
   session, so run `piquelctl setup` again and open its new link.

4. Once the steps before it are ready, select **Move the dashboard**. piqueld
   saves the address, rotates the setup link and restarts. Your browser
   waits until this piqueld answers at the new address, then opens it with
   the fresh link, which goes on to the account. The same happens when
   another step's button finds the dashboard ready to move. Stay connected to your tailnet for a tailnet address or
   your own domain.

   ![Onboarding waiting for piqueld to restart at its tailnet address](../../images/getting-started/onboarding-restarting.png)

   If the new address never comes up, move the dashboard back to localhost;
   see [troubleshooting](#troubleshooting). To start over before you
   create the account, select **Choose another address**. Reloading the page
   keeps your place.

5. When the address is ready, **Create your account** appears below the
   steps. Choose a **Username**, optionally a display name, and keep
   `My passkey` or name the device under **Passkey name** (such as
   `Laptop`).

   ![The "Create your account" form below the ready steps, with the username alice, the display name Alice, and the passkey name Laptop](../../images/getting-started/create-account.png)

6. Select **Create account with a passkey**, and save the passkey when your
   browser asks.

## Check that it works

When you see **You're all set**, you're signed in. Choose **Open applications**
to [deploy your first application](first-app.md). You can do this before you
enable public traffic, connect an agent or install a CLI on your computer.

![The signed-in welcome page with Open applications and Go to the dashboard](../../images/getting-started/next-steps.png)

You can also come back to these tasks later.

- **Sign in from your terminal** shows how to [sign in to the CLI](#sign-piquelctl-in).
  Using `--url` for login sets the address for that command only.
- **Serve apps on the internet:** **Open Settings** opens
  **Settings → Networking**, where you turn on
  [public traffic](../networking/routes.md#enable-the-gateway) under
  **Ingress** and give hosted agents such as claude.ai a
  [public MCP hostname](../networking/mcp.md). To keep host ports closed,
  connect a [Cloudflare Tunnel](../networking/cloudflare.md#create-the-tunnel)
  in **Settings → Connections** instead.
- **Connect an AI agent:** **Connect an agent** opens the dashboard's
  [new agent](../accounts/agents.md#create-an-agent) page.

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

The command prints each step as it goes, with what you have to do for it.
When a node needs approving, it warns with the Tailscale login URL: open it,
sign in, and approve the device. The command waits for that, and for piqueld
to restart at the new address, up to `--wait-timeout` (15 minutes by default).
It then prints the setup link. Open it at that address and create your account
as above.

To see the steps without taking any:

```console
sudo piquelctl setup status --tailscale
```

Each step is `ready`, `pending` or `blocked`, with what to do next. A setting
the configuration file sets, such as `[tailscale]`,
counts as done when it serves the address, and blocks the step with the
setting to change when it doesn't. If none of your DNS providers covers
the dashboard hostname, you can add another during setup.

**DNS zone** is `blocked` while the zone's provider fails its check, since the
dashboard couldn't get a certificate at the new address. Fix the credentials
or wait for the provider, run `sudo piquelctl dns refresh`, then run
`setup resume` again.

**Private routes** is `pending` while the gateway and the apps node start, or
wait for you to log the node in or approve it. Once they have been down for a
minute for any other reason, the step is `blocked` with the cause. piqueld
keeps retrying: fix the cause, then run `setup resume` again.

To stop instead of waiting, add `--no-wait`. If the command moved the
dashboard, it prints the new setup link, which replaces the earlier one: open
it once piqueld has restarted. Continue later with the same address:

```console
sudo piquelctl setup resume --tailscale
```

`resume` works out where setup stands from piqueld's state, so it also picks
up steps taken in onboarding. Without an address, it keeps the dashboard
where it is.
Add `--json` to any of these commands for a machine-readable result.

### Let an AI agent take the steps

An AI agent with a shell on the host, such as Claude Code, can run these
commands for you: ask it to set up piqueld, naming the address you want. It
runs `sudo piquelctl setup status --json` to see the steps, and
`sudo piquelctl setup resume --no-wait --json` to take them. Two steps stay
yours, because they give access:

- **Approving a tailnet device:** open the Tailscale login URL yourself and
  approve the device.
- **Creating the first account:** open the setup link yourself and register
  your passkey. Anyone with the link can create that account.

Once the first account exists, setup is done: connect the agent to piqueld
as an [agent](../accounts/agents.md) instead.

## Sign piquelctl in

Skip this section if you plan to use the dashboard.

On the host, `piquelctl` connects to the daemon's socket. Root doesn't need to
sign in there: `sudo piquelctl` acts as the
[host operator](../accounts/recovery.md#the-host-operator). Members of
the `piqueld` group sign in as themselves.

On another machine, [install piquelctl](../reference/cli.md#installing).
Set the dashboard address in each shell where you run the commands.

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

- **The DNS provider check blocks setup.** If no provider covers the hostname, two claim the same zone, or the
  zone's provider failed its last check, the step lists each DNS provider
  with its zones and what is wrong with it:

  - Select **Edit** to replace an account's credentials, or **Delete** to
    remove a wrong or duplicate account.
  - Select **Check again** after changing zones or permissions at the
    provider, or once its outage ends. The dashboard can't move until the
    check succeeds.
  - A **Read-only** provider comes from the configuration file. Change it
    there and restart piqueld, which also ends the setup session.
  - An **Unused** account has the same name as one of those, which piqueld
    uses instead. You can only delete it.

  On the host, `piquelctl dns provider list`, `set` and `delete`, and
  `piquelctl dns refresh`, do the same.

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
- **Onboarding says the piqueld answering isn't this one restarted.** The
  new address reaches another piqueld installation, or this one hasn't
  stopped yet, so the page keeps your setup link to itself. Wait a little
  longer, and check which machine the address points at. The page goes on
  once the right one answers. You can also move the dashboard back, as
  above.
- **Onboarding keeps waiting, but the new address works in another tab.**
  Your browser can open the address, but doesn't let the page check it. Make
  sure the address points at this host, then run `sudo piquelctl setup` there
  and open the link it prints.
- **Caddy cannot read `/config/caddy/autosave.json`.** On the host, check
  the owner and security labels of Caddy's three mounts. For the default
  data directory, run:

  ```console
  sudo ls -ldZ /var/lib/piqueld/ingress/{config,config/caddy,config/caddy/autosave.json,data,control}
  ```

  Caddy runs as the daemon's user. Keep the file private. It can contain
  private keys. On SELinux hosts, check for a denial with
  `sudo ausearch -m AVC -ts recent -c caddy -i`. If SELinux denied Caddy
  access, check the [container labels on the bind mounts](https://docs.docker.com/engine/storage/bind-mounts/#configure-the-selinux-label).
  Leave the rest of the data directory private to piqueld.

- **Waiting for the dashboard** on your own domain means the browser
  reached the gateway. The page checks for recovery automatically and
  shows troubleshooting steps after 15 seconds. If `sudo piquelctl status`
  shows piqueld is running, check that Caddy can connect to
  `ingress/control/dashboard.sock` in piqueld's data directory. On SELinux
  hosts, [check access with `sudo piqueld doctor`](selinux.md), then run
  `sudo ausearch -m AVC -ts recent -c caddy -i` and look for the socket
  name and a `connectto` denial.

- **The apps node hasn't created `tailscaled.sock`.** The apps node is
  separate from the dashboard's Tailscale node. Check that its container
  can write to `ingress/tailscale/run` and `ingress/tailscale/state` in
  piqueld's data directory and read `ingress/tailscale/config`. On SELinux
  hosts, check `sudo ausearch -m AVC -ts recent -c tailscaled -i`. If
  `tailscaled` failed to bind the socket and the container is still waiting
  for it after you fixed the permissions, restart just the apps container.
  Find its name with `sudo docker ps -a --filter name=piqueld-ingress- --format '{{.Names}}'`
  and run `sudo docker restart NAME` with the name ending in `-tailscale`
  for this installation. Keep the state directory, which holds the node's
  identity. Continue with the same dashboard hostname.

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
