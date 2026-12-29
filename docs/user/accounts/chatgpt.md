# Connect ChatGPT

Connect ChatGPT to your piqueld instance to check what's running or
investigate a deployment. You choose which applications ChatGPT can see
and what it can do. Start with read-only access.

## Before you start

- Sign in to the dashboard with your account and passkey. If the dashboard
  is private, keep your browser connected to its network for sign-in.
- Check that your [ChatGPT workspace allows custom MCP
  servers](https://developers.openai.com/plugins/deploy/connect-chatgpt).
- ChatGPT's servers need a way to reach piqueld. This guide uses a
  [public MCP hostname](../networking/mcp.md#set-it-up). It exposes only
  MCP and OAuth sign-in. Your dashboard can stay private.

## Add your server

1. In piqueld, open **Agents**, select **New agent**, then **ChatGPT**.
2. Keep **Public URL** selected. If there's no endpoint yet, select
   **Set MCP hostname** or ask an administrator to set it. Saving the
   hostname restarts piqueld.
3. Select **Copy** under **MCP endpoint URL**. Keep the whole address,
   including `/api/v1/mcp`.

   ![Connect ChatGPT with Public URL selected and the OAuth settings below the endpoint](../../images/accounts/chatgpt.png)

4. Select **Open ChatGPT Plugins**. In [Plugins](https://chatgpt.com/plugins),
   select **+**, then **Add custom MCP server**. You're adding your own
   instance, so you won't need to find it in the directory.
5. Name the plugin after the instance, for example `piqueld home`.
   Give it a short description such as “Check deployments on my home
   server.” Under **Connection**, paste the URL you copied.
6. Choose **OAuth**. If ChatGPT asks you to review the settings, use
   the following choices.

   | Setting | What to choose |
   | --- | --- |
   | Registration method | **Client Identifier Metadata Document (CIMD)**. You don't need a client ID, secret or agent token. |
   | Default scopes and Base scopes | Leave both empty. You choose permissions in piqueld. |
   | OIDC enabled | Leave off. ChatGPT can connect without OpenID Connect. |
   | Callback, endpoints and resource | Keep the addresses ChatGPT discovers. |

7. Review ChatGPT's warning and select **Create as a plugin** if you agree.
   When your browser opens piqueld, [check the return address and approve
   the access](../networking/mcp.md#approve-on-the-consent-page). Review
   the tools ChatGPT discovers and install the plugin.

## Check that it works

Start a new chat, type `@`, select your plugin and ask:

> Call `get_effective_grants` and tell me who I'm signed in as. If I can
> read applications, use `list_applications` to show the ones I can see.
> Don't change anything.

A reply with your identity and grants confirms that ChatGPT can call a
tool. An empty list means the agent sees no applications. Check its
[effective access](agents.md#check-access-from-an-mcp-client) before
assuming the instance is empty.

In **Agents**, select the agent to [change its access](agents.md#change-an-agents-access),
[pause it](agents.md#pause-or-resume-an-agent) or
[revoke it](agents.md#revoke-an-agent). If it expires, connect again and
approve a new agent.

## Connect another instance

Repeat [Add your server](#add-your-server) with the second instance's
MCP URL. Give it a distinct name such as `piqueld work` and approve its
access on that instance's dashboard. Each instance has its own agent.

When you start a chat, select the plugin by name with `@`. Before asking
for a change, have it call `get_system_status` and compare the public MCP
URL it reports, when configured, with the one you copied. Ask it to call
`get_effective_grants` to check its access on that instance. Two servers
can have applications with the same name.

## Troubleshooting

- **ChatGPT can't reach the server.** Check that you copied the public
  MCP URL, including its path. [Check the endpoint and OAuth
  discovery](../networking/mcp.md#check-that-it-works) from outside your
  private network.
- **piqueld rejects `private_key_jwt`.** Older versions can reject ChatGPT's
  preferred method. Choose **Dynamic Client Registration (DCR)** in
  ChatGPT and try again. If **Registration URL** is missing, check that
  your server [serves OAuth registration](../networking/mcp.md#what-piqueld-serves).
- **ChatGPT reports no supported scopes or OIDC configuration.** Both
  messages are expected. Leave the scopes empty and OIDC off.
- **The plugin is installed but ChatGPT can't call tools.** Select it
  in a new chat. Check the agent's expiry, status and
  [activity](agents.md#see-what-an-agent-did) in piqueld.

If ChatGPT can't open the documentation site, share
[this guide on GitHub](https://github.com/sourceorigin-dev/piqueld/blob/main/docs/user/accounts/chatgpt.md).
