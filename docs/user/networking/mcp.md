# Let claude.ai connect to piqueld

This page puts piqueld's MCP endpoint on the internet, so that MCP clients
running there, such as claude.ai, can reach it. claude.ai connects from
Anthropic's servers, not from your browser, so it can't reach an endpoint on
your tailnet. piqueld's API and dashboard stay off the internet: it serves
the endpoint on an MCP hostname, a public hostname on which it accepts MCP
requests and the OAuth discovery documents that tell clients where to sign
in, and nothing else.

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

1. Set the hostname in your configuration:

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

2. Rebuild the system, or restart the daemon. piqueld reads the setting only
   when it starts.

3. Create the hostname's DNS records, as for a public route: an A record to
   your server, or a proxied CNAME record to your tunnel. If piqueld
   [manages your DNS records](dns-records.md), it creates them.

   The gateway gets the hostname's certificate like a public route's. Through
   a tunnel, Cloudflare serves its HTTPS.

The MCP endpoint's address is then `https://mcp.example.com/api/v1/mcp`.

## Check that it works

From any machine, a request to the endpoint without a token gets a 401 that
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

A request for anything else on the hostname gets a 404:

```console
$ curl -s -o /dev/null -w '%{http_code}\n' https://mcp.example.com/api/v1/status
404
```

## What piqueld serves

On the MCP hostname, piqueld serves only these paths:

| Path | What it is |
| --- | --- |
| `/api/v1/mcp` | The MCP endpoint. It takes only agents' tokens: others get 403 `agent_required`. |
| `/.well-known/oauth-protected-resource/api/v1/mcp` | The endpoint's protected resource metadata ([RFC 9728](https://www.rfc-editor.org/rfc/rfc9728)): its address, and the server that signs its clients in. |
| `/.well-known/oauth-protected-resource` | The same document, for clients that look for it at the root. |

Any other path gets a 404, and any method but `POST` for the endpoint and
`GET` for the documents gets a 405. Request bodies over 2 MiB are refused, as
on the API. Beyond 32 requests at once, piqueld answers 503 until one ends,
and a request that takes over a minute, sending its body included, gets 408.
Plain HTTP requests are redirected to HTTPS. Through a tunnel, Cloudflare
redirects them once **Always Use HTTPS** is on.

Your website's origin, `auth.public_url`, serves the same documents, naming
the endpoint at its own address, such as
`https://piqueld.example.com/api/v1/mcp`. MCP clients on your tailnet, such as
Claude Code, can connect there without the MCP hostname.

## Behind your own reverse proxy

piqueld serves the MCP hostname whenever `mcp_hostname` is set, even with
`ingress.enabled = false`. It listens on a Unix socket in its data directory,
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
