# Connect MCP clients to piqueld

Use a public MCP hostname for clients that connect from outside your
tailnet. For example, claude.ai connects from Anthropic's servers even
when your browser can reach the dashboard privately. The public hostname
serves only MCP and OAuth sign-in. Your dashboard and API can stay private.

If you already have the public endpoint, go straight to
[ChatGPT](../accounts/chatgpt.md),
[claude.ai](#connect-from-claudeai), [Claude Code](#connect-from-claude-code)
or [T3 Code](#connect-from-t3-code). To stop one client without interrupting
the others, [pause or revoke its agent](#disconnect-an-app).

A client signs in with OAuth: you approve it on your dashboard, which creates
an [agent](../introduction.md#concepts) that acts for your account with the
access you choose. You never copy a token.

## Before you start

- The gateway serves public routes, on ports 80 and 443 or through a
  [Cloudflare Tunnel](cloudflare.md#serve-public-routes-through-a-cloudflare-tunnel);
  see [Serving an application over HTTPS](routes.md). Or you run
  [your own reverse proxy](#behind-your-own-reverse-proxy).
- A hostname for MCP alone, such as `mcp.example.com`. Applications can't
  route it or any name below it, so don't pick your website's domain: with
  `mcp.example.com`, `example.com` and its other subdomains stay available.
  It must differ from the [webhook hostname](webhooks.md), the
  [dashboard hostname](private-routes.md#serve-the-dashboard-on-your-own-domain)
  and your website's own, `auth.public_url`.

## Set it up

1. Set the MCP hostname, which piqueld applies by restarting. Setting it
   needs `settings:manage`. On the dashboard's **Settings** page, open the
   **Networking** tab and select **Set MCP hostname** on the **Addresses**
   card. Enter the hostname and select **Save and restart**. The dashboard
   shows the restart's progress and reconnects once piqueld is back. The
   **Change** and **Remove** buttons next to it change or remove it later.

   With the CLI, run:

   ```console
   piquelctl addresses set-mcp mcp.example.com
   ```

   It prints the new endpoint and restarts piqueld. Through the API, send
   `PUT /api/v1/system/addresses/mcp` with `{"hostname": "mcp.example.com"}`.
   You can also enter it as the **MCP hostname** while
   [creating your first account](../getting-started/first-account.md).

   To pin it instead, set it in your configuration, where it replaces the
   stored hostname:

   ```nix
   services.piqueld.settings.ingress = {
     enabled = true;
     mcp_hostname = "mcp.example.com";
   };
   ```

   Or, in `config.toml`:

   ```toml
   [ingress]
   enabled = true
   mcp_hostname = "mcp.example.com"
   ```

2. If you set it in the configuration, rebuild the system, or restart the
   daemon. piqueld reads the setting only when it starts.

3. Create the hostname's DNS records, as for a public route: an A record to
   your server, or a proxied CNAME record to your tunnel. If piqueld
   [manages your DNS records](dns-records.md), it creates them.

   The gateway gets the hostname's certificate like a public route's. Through
   a tunnel, Cloudflare serves its HTTPS.

The MCP endpoint's address is then `https://mcp.example.com/api/v1/mcp`.

## Connect from claude.ai

1. In claude.ai, add a custom connector, under **Settings**, then
   **Connectors**. Give it the endpoint's address,
   `https://mcp.example.com/api/v1/mcp`, and no client ID or secret.
2. Select **Connect**. claude.ai opens your dashboard's
   [consent page](#approve-on-the-consent-page). Sign in with your passkey if
   the dashboard asks.
3. Approve the request. Your browser returns to claude.ai, which lists
   piqueld's tools.

claude.ai keeps the connection working by itself until the agent expires or
you [disconnect it](#disconnect-an-app).

## Connect from Claude Code

Claude Code runs on your machine, so on your tailnet it can use your
website's origin instead of the MCP hostname:

```console
$ claude mcp add --transport http piqueld https://piqueld.example.com/api/v1/mcp
```

Then run `/mcp` in Claude Code and choose **piqueld** to sign in. Claude Code
opens the [consent page](#approve-on-the-consent-page) in your browser. Once
you approve, it connects.

Outside your tailnet, use the MCP hostname's address instead. On your
tailnet, Claude Code and other MCP clients can also connect with an agent
token you create yourself, sent in an `Authorization: Bearer` header, without
OAuth. The MCP hostname refuses such tokens: it takes only tokens from OAuth
sign-in.

## Connect from T3 Code

1. In T3 Code, add an HTTP MCP server with the endpoint's address, such as
   `https://mcp.example.com/api/v1/mcp`. If T3 Code can reach your website
   directly, you can use `https://piqueld.example.com/api/v1/mcp` instead.
2. Leave **Client registration** on **Automatic**. T3 Code registers itself
   when you sign in.
3. Start sign-in and select **Open sign-in page**. On the
   [consent page](#approve-on-the-consent-page), check the return address
   and access, then select **Approve**.
4. Copy the full address from your browser's address bar, even if the
   browser says it can't reach `127.0.0.1`. The address contains a one-time
   code that expires in a minute.
5. Paste it into **Address of the page your browser opened** in T3 Code's
   sign-in dialog and select **Finish sign-in**.

## Approve on the consent page

The consent page is at `/dashboard/oauth/authorize` on your website. MCP
clients open it for you: it shows the request they started.

It shows:

- **The app's name**, from its client metadata document, and the address
  approving returns you to. Approve only a request you started yourself, from
  that app. An app that [registered itself](#how-clients-sign-in) chose its
  own name, which piqueld can't confirm: the page says so, and only the
  address approving returns you to tells you where the code goes.
- **Agent name**: the name of the agent that approving creates. It starts as
  the app's name, shortened if needed to fit 200 bytes.
- **Expires in days**: how long the agent lasts, at most
  [`auth.max_agent_days`](../reference/daemon-settings.md#authmax_agent_days).
- The access editor: what the agent may do. It offers only the permissions
  agents may hold, and only within your own access. It starts read-only.

Review **What this app can do** before you approve. It lists the
applications for each action after applying your own access limits.
Read-only access can include sensitive logs. The deploy preset can reach
production and read preview logs. Developer access can also let the app
edit and deploy its own code, which can read the application's secrets.
None of these presets includes creating applications. Select `apps:create`
separately if needed.

![The developer preset can reach production and read logs but cannot create applications](../../images/accounts/agent-consent.png)

A grant on every application also covers future ones. To change access
later, [edit the agent's grants](../accounts/agents.md#change-an-agents-access).

Select **Approve** to create the agent. If you signed in more than two
minutes ago, the dashboard asks for your passkey first. Your browser then
returns to the app, which finishes connecting within a minute. Select
**Deny** to return to the app without connecting it.

The host operator can't approve a request: each agent belongs to an account.
Sign in with an account.

## Disconnect an app

Revoke the app's agent. The app's tokens stop working at once, and it must
ask you to approve it again.

- On the dashboard, open **Accounts**, then your account's **Access** tab. Under
  **Sessions and API tokens**, the agent's row says
  **Connected by** and the app's client ID, or, for an app that registered
  itself, its name. Select **Revoke**.
- With the CLI, find the agent's ID with `piquelctl token list`, which says
  `connected by` and the app's client ID or name under it, then run
  `piquelctl token revoke <id>`.

To stop it for a while instead, pause the agent: every request with its
tokens is refused until you resume it, and the app stays connected, so it
works again as soon as you do.

## Check that it works

The **Addresses** card, on the **Networking** tab of the dashboard's
**Settings** page, shows the
addresses piqueld serves. Or show them with the CLI:

```console
$ piquelctl addresses status
Dashboard: https://piqueld.example.com
MCP endpoint: https://piqueld.example.com/api/v1/mcp
Public MCP endpoint: https://mcp.example.com/api/v1/mcp
Webhook URL: none
```

Open **Daemon status** and select **Run checks** under **Installation checks**,
or run `piquelctl doctor`. Both require `system:read`. **Public MCP endpoint**
checks DNS, HTTPS and OAuth discovery from the daemon. It skips this check
when you have no public MCP hostname. The check sends no credentials,
registers no client and stops at the first problem. The expected 401 appears
in the audit trail as a denial. To avoid repeated denials, the daemon
reuses the result, including a timeout, for ten seconds. After a fix, wait
ten seconds and run the check again.

A daemon can reach an address that a hosted client can't, or the reverse.
Repeat the following checks from outside your network, without credentials.
A request to the endpoint without a token gets a 401 that
says where to find its sign-in details:

```console
$ curl -s -o /dev/null -D - -X POST https://mcp.example.com/api/v1/mcp | grep -i www-authenticate
www-authenticate: Bearer resource_metadata="https://mcp.example.com/.well-known/oauth-protected-resource/api/v1/mcp"
```

That address returns the endpoint's address and the server that signs its
clients in:

```console
$ curl -s https://mcp.example.com/.well-known/oauth-protected-resource/api/v1/mcp
{"resource":"https://mcp.example.com/api/v1/mcp","authorization_servers":["https://mcp.example.com"],"bearer_methods_supported":["header"],"resource_name":"piqueld"}
```

Check the issuer's metadata too:

```console
$ curl -sS https://mcp.example.com/.well-known/oauth-authorization-server
```

Look for the same HTTPS origin in `issuer`, with `/oauth/authorize`,
`/oauth/token` and `/oauth/register` on that origin. Check that
`code_challenge_methods_supported` includes `S256`.

A request for anything else on the hostname gets a 404:

```console
$ curl -s -o /dev/null -w '%{http_code}\n' https://mcp.example.com/api/v1/status
404
```

## What piqueld serves

On the MCP hostname, piqueld serves only these paths:

| Path | What it is |
| --- | --- |
| `/api/v1/mcp` | The MCP endpoint. It takes only access tokens from OAuth sign-in on this hostname: any other token gets 401 `token_audience_mismatch`. |
| `/.well-known/oauth-protected-resource/api/v1/mcp` | The endpoint's protected resource metadata ([RFC 9728](https://www.rfc-editor.org/rfc/rfc9728)): its address, and the server that signs its clients in. |
| `/.well-known/oauth-protected-resource` | The same document, for clients that look for it at the root. |
| `/.well-known/oauth-authorization-server` | The authorization server metadata ([RFC 8414](https://www.rfc-editor.org/rfc/rfc8414)): where clients sign in and get tokens. |
| `/oauth/authorize` | Where a client sends your browser to sign in. It checks the request, then sends you to the consent page on your website. |
| `/oauth/token` | Where a client exchanges its code, or its refresh token, for tokens. |
| `/oauth/register` | Where a client without a client ID metadata document registers itself ([RFC 7591](https://www.rfc-editor.org/rfc/rfc7591)). |

Any other path gets a 404, and any method but `POST` for the endpoint,
`/oauth/token` and `/oauth/register`, and `GET` for the rest, gets a 405. Request bodies over 2 MiB
are refused, as on the API. Beyond 32 requests at once, piqueld answers 503
until one ends, and a request that takes over a minute, sending its body
included, gets 408. Plain HTTP requests are redirected to HTTPS. Through a
tunnel, Cloudflare redirects them once **Always Use HTTPS** is on.

Your website's origin, `auth.public_url`, serves the same paths, naming the
endpoint at its own address, such as `https://piqueld.example.com/api/v1/mcp`.
MCP clients on your tailnet, such as Claude Code, can connect there without
the MCP hostname.

## How clients sign in

piqueld signs clients in with OAuth 2.1's authorization code flow:

- Clients identify themselves with a client ID metadata document: their
  client ID is the `https` address of a JSON document that names them and
  lists where they may send your browser back. piqueld fetches it, from
  public addresses only, and keeps it for 10 minutes.
- Clients without one, such as T3 Code, register themselves at
  `/oauth/register` with their name and up to 8 redirect addresses. Anyone
  can register, under any name, so the consent page marks such an app as
  registered by itself. piqueld stores nothing: the client ID it returns
  holds the registration, and it checks that ID each time the client uses
  it.
- Clients prove they started the request with PKCE (`S256`). They have no
  secret.
- On HTTPS, the browser returns the sign-in server's address (`iss`) to
  the client whether you approve or deny access. Clients can check it
  against the issuer they discovered. When you connect through the public
  MCP hostname, that hostname stays the issuer throughout sign-in.
  Leave `iss` out of the redirect address you register or use.
- An access token lasts an hour, and works only on the MCP endpoint at the
  address it was issued for. Elsewhere it gets 401
  `token_audience_mismatch`.
- A refresh token gets a new access token, and is replaced by a new refresh
  token each time. Only a leaked refresh token or authorization code is used
  twice, so reusing either revokes the agent and ends all its tokens. So does
  a code sent back with the wrong client, redirect address or PKCE verifier.
  Connect the app again to get a new agent.
- Each address may make about 30 token requests a minute, on a rate limit
  separate from interactive sign-ins; past that, it gets 429 and waits a
  minute.
- Both stop working when the agent expires or is revoked.

To check whether the client renewed its access, open the agent's **Access**
tab or run `piquelctl agent show <id>`. **Last OAuth refresh** appears after
piqueld records a successful refresh. The initial sign-in and ordinary tool
calls don't set it. Refreshing doesn't extend the agent's expiry.

## Behind your own reverse proxy

piqueld serves the MCP hostname whenever `mcp_hostname` is set, even with
public traffic, `ingress.public`, off. It listens on a Unix socket in its data directory,
`/var/lib/piqueld/ingress/control/mcp.sock` by default. Without the gateway,
another reverse proxy can forward to it:

- It serves HTTPS for the MCP hostname.
- It forwards only the paths [above](#what-piqueld-serves) to the socket.
- It sets `X-Forwarded-For` to the client's address alone. piqueld refuses a
  request without it with 403 `untrusted_client`.
- It runs as the daemon's user, `piqueld`, the only one that can open the
  socket.

Without the gateway, piqueld doesn't manage the hostname's DNS records or
certificate: you create the records, and your proxy gets the certificate.

## Troubleshooting

If **Connect an app** says **Couldn't verify the app**, piqueld hasn't
granted access. Select **Check again** after a connection or server
failure. If your session expired or has limited access, sign in to the
dashboard with your full account and reconnect from the client. For a
client configuration error, correct the settings and restart sign-in.

The page shows the failed step and, for an API error,
the HTTP status, error code and request ID if available. Select **Copy**
to copy these details without the sign-in link or error message. If the
browser doesn't allow copying, select the text instead.

![A refused request with error details, a Copy button and a link to MCP sign-in help](../../images/accounts/agent-sign-in-error.png)

Start with the step that failed. If the client can't discover the server,
[check the public endpoint](#check-that-it-works). If the browser reached
piqueld, check the client registration, callback and consent steps below.
Start a new sign-in from the client after correcting a setting. Avoid
sharing sign-in links, callback URLs, authorization codes or tokens.

- **The client shows an error instead of the consent page, or the consent
  page says the request is invalid.** Check the step named in the message.
  A client ID must be an `https` address on a public host, its
  document must be JSON with a `client_id` equal to that address, and it
  must list, exactly, the redirect address the client used. That address
  must be `https`, or `http` on `localhost`, `127.0.0.1` or `[::1]`.
  If the document lists `token_endpoint_auth_methods_supported`, it must
  include `none`. Otherwise, `token_endpoint_auth_method` must be `none`
  or absent.
- **The client can't register, with `invalid_redirect_uri` or
  `invalid_client_metadata`.** Check the registration fields in the
  client. A client that registers itself must be public
  (`token_endpoint_auth_method` `none`) and list 1 to 8 redirect addresses,
  each `https`, or `http` on `localhost`, `127.0.0.1` or `[::1]`.
- **The token exchange or refresh fails with `invalid_grant`.** Check that
  the client uses the same MCP endpoint throughout sign-in. Codes expire
  after a minute. A code or refresh token can be used only once. If the
  agent expired or was revoked, reconnect from the client and approve a
  new agent. Never retry an old callback.

- **Every path on the MCP hostname gets a 404.** Check that the daemon
  restarted after you set `mcp_hostname`, and that the hostname's DNS
  records point at this server.
- **The endpoint answers 403 `browser_access_denied`.** The request reached
  piqueld with another `Host` than the MCP hostname. Forward the hostname
  unchanged.
- **A route for the MCP hostname, or a name below it, is refused with
  `hostname_conflict`.** piqueld keeps it for its MCP endpoint.
- **The daemon doesn't start, with `ingress.mcp_hostname must differ from
  ingress.webhook_hostname`, or `ingress.private.dashboard_hostname must
  differ from ingress.mcp_hostname`.** Use a different hostname for each.
- **Setting the hostname is refused with `hostname_conflict`.** It is your
  website's, the webhooks' or the dashboard's hostname, or an application's
  route uses it, a name below it, or a wildcard covering it. The message
  names the route when you can read its application. Use a different
  hostname, or remove that route and deploy first. Nothing is saved and
  piqueld doesn't restart.
- **Setting the hostname is refused with `integration_pinned`.** The
  configuration file sets `ingress.mcp_hostname`. Change it there instead.
- **The daemon's log says `the stored hostname is not served`, with
  `setting=ingress.mcp_hostname`.** The configuration file, or another of
  piqueld's hostnames, now uses that hostname for something else. Set another
  one, or remove it with `piquelctl addresses remove-mcp`.
