# Connect ChatGPT

Connect ChatGPT to your piqueld instance to check what's running or
investigate a deployment. You choose which applications ChatGPT can see
and what it can do. Start with read-only access.

Already connected? Try a [prompt for your agent](agents.md#prompts-to-try)
to check health, investigate a deployment or review a plan.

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
2. Under **Public MCP connection**, check the endpoint.
   If there's no endpoint yet, select
   **Set MCP hostname** or ask an administrator to set it. Saving the
   hostname restarts piqueld. Keep the tab open or reload it to resume
   ChatGPT setup. Once DNS and HTTPS are ready, [check the endpoint
   from outside your network](../networking/mcp.md#check-that-it-works).
3. Select **Copy** under **MCP endpoint URL**. Keep the whole address,
   including `/api/v1/mcp`.

   ![Connect ChatGPT with the public MCP endpoint and OAuth settings](../../images/accounts/chatgpt.png)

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

1. In piqueld, under **Check the connection**, copy the prompt.
2. Start a new chat, type `@`, select your plugin and send the prompt.

   > Call `get_effective_grants` and tell me who I'm signed in as and
   > what I can do. Use `list_applications` to show the applications I
   > can see. Don't change anything.

3. Select **View agents** in piqueld. Open the agent you approved and
   check **Activity** for a new **Allowed** entry for
   `get_effective_grants`. Match the time to your request. A reply
   with your identity and grants confirms the call worked even if the
   application list is empty.

Approval creates the agent. **Active** means the agent is enabled.
ChatGPT still has to exchange the approval code for a token.
**Last MCP client** appears on the **Access** tab when the client
identifies itself during initialization. Check the tool list in ChatGPT
to confirm discovery. If you see the agent but no tools, check that
ChatGPT finished sign-in and installed the plugin. If the application
list is empty, [check the agent's access](agents.md#check-access-from-an-mcp-client).

In **Agents**, select the agent to [change its access](agents.md#change-an-agents-access),
[pause it](agents.md#pause-or-resume-an-agent) or
[revoke it](agents.md#revoke-an-agent). If it expires, [sign in again](agents.md#reconnect-an-mcp-client).
If you approved more than one agent, [identify the one ChatGPT uses](agents.md#identify-an-old-connection)
before removing an old connection.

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
- **ChatGPT sees no applications.** [Check filters and effective
  access](agents.md#if-the-agent-sees-no-applications) before changing
  permissions or creating an application.
- **The plugin is installed but ChatGPT can't call tools.** Select it
  in a new chat. Check the agent's expiry, status and
  [activity](agents.md#see-what-an-agent-did) in piqueld.

If ChatGPT can't open the documentation site, share
[this guide on GitHub](https://github.com/sourceorigin-dev/piqueld/blob/main/docs/user/accounts/chatgpt.md).
