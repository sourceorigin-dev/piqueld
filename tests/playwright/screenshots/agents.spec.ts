import { adminToken, confirmPasskey, expect, rewrite, submitRegistration } from '../fixtures.js';
import { test, accountForm, agent, agents, createAgent, newAgent, shoot } from './docs.js';

// docs/user/accounts/agents.md: the New agent dialog, the Agents page with
// an active and a paused agent, and an agent's access and activity.
test('agents', async ({ page, daemon, cli, passkeys, request }) => {
  void passkeys;
  await accountForm(page, daemon.setup);
  await submitRegistration(page);
  // Creating agents needs a recent passkey sign-in, which a setup link's
  // session isn't.
  await confirmPasskey(page);
  const admin = await adminToken(page, 'Screenshots');
  for (const name of ['blog', 'shop']) {
    const created = await cli.run(['app', 'create', name, '--yes'], admin);
    expect(created.code, created.stderr).toBe(0);
  }
  // Revoked, so that the audit trail and credentials show only the guide's.
  const revoked = await cli.run(['logout'], admin);
  expect(revoked.code, revoked.stderr).toBe(0);

  await rewrite(page, '/api/v1/system/addresses', data => { data.public_traffic = 'direct'; });
  await page.goto('/dashboard/agents/new');
  await page.getByRole('button', { name: /ChatGPT/ }).click();
  await expect(page.getByRole('button', { name: 'Set MCP hostname' })).toBeVisible();
  await shoot(page, 'accounts/agent-public-endpoint', page.locator('.wizard-card'));

  await rewrite(page, '/api/v1/system/status', data => { data.mcp_url = 'https://mcp.example.com/api/v1/mcp'; });
  await page.goto('/dashboard/agents/new');
  await page.getByRole('button', { name: /Claude Code/ }).click();
  await page.getByRole('radio', { name: /Public URL/ }).check();
  await expect(page.locator('.wizard-card .secret-box')).toContainText('https://mcp.example.com/api/v1/mcp');
  await shoot(page, 'accounts/agent-connection', page.locator('.wizard-card'));
  await page.getByRole('button', { name: 'Back', exact: true }).click();
  await page.getByRole('button', { name: /ChatGPT/ }).click();
  await expect(page.locator('.wizard-card .secret-box')).toContainText('https://mcp.example.com/api/v1/mcp');
  await shoot(page, 'accounts/chatgpt', page.locator('.wizard-card'));
  const wizard = await newAgent(page, 'developer', ['blog']);
  await expect(wizard.getByText('apps:write on blog', { exact: true })).toBeVisible();
  await shoot(page, 'accounts/new-agent', wizard);
  const claude = await createAgent(page, 'claude-code', 'developer', ['blog']);
  const reviewer = await createAgent(page, 'reviewer', 'read-only');

  const headers = { Authorization: `Bearer ${claude}`, Accept: 'application/json, text/event-stream' };
  const mcp = async (method: string, params: object) => {
    const response = await request.post(`${daemon.origin}/api/v1/mcp`, {
      headers, data: { jsonrpc: '2.0', id: 1, method, params },
    });
    expect(response.ok()).toBe(true);
    return (await response.json()).result;
  };
  await mcp('initialize', {
    protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'claude-code', version: '2.1.0' },
  });
  const check = await mcp('tools/call', { name: 'get_effective_grants', arguments: {} });
  expect(check.isError).toBe(false);

  // What the guide's agent does: a change it may make, one it may not, and,
  // once paused, any request at all.
  const added = await cli.run(['app', 'service', 'add', 'blog', 'web', 'nginx:stable', '--yes'], claude);
  expect(added.code, added.stderr).toBe(0);
  const refused = await cli.run(['app', 'create', 'wiki', '--yes'], claude);
  expect(refused.code).not.toBe(0);
  await agent(page, 'reviewer', 'Access');
  await page.locator('.detail-head').getByRole('button', { name: 'Pause', exact: true }).click();
  await expect(page.locator('.detail-head')).toContainText('Paused');
  const paused = await cli.run(['app', 'list'], reviewer);
  expect(paused.code).not.toBe(0);

  await agents(page, 2);
  await shoot(page, 'accounts/agents-page', page.getByRole('list', { name: 'Agents' }));

  await agent(page, 'claude-code', 'Access');
  await expect(page.getByText('claude-code 2.1.0', { exact: true })).toBeVisible();
  await shoot(page, 'accounts/agent-access', page.locator('section.card').last());

  await agent(page, 'claude-code', 'Activity');
  const activity = page.getByRole('region', { name: 'Activity' });
  await expect(activity.getByRole('row').filter({ hasText: 'get_effective_grants' })).toContainText('Allowed');
  await expect(activity.getByRole('row').filter({ hasText: 'Denied' }).first()).toBeVisible();
  await expect(activity.locator('dl')).toContainText('HTTP 403');
  await shoot(page, 'accounts/agent-activity', activity);

  await page.goto('/dashboard/oauth/authorize?response_type=code');
  await expect(page.getByRole('heading', { name: "Couldn't verify the app" })).toBeVisible();
  await shoot(page, 'accounts/agent-sign-in-error', page.locator('.card').filter({ hasText: "Couldn't verify the app" }));
});
