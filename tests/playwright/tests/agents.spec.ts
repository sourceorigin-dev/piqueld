import { apply, expect, rewrite, test, webManifest } from '../fixtures.js';

test('the dashboard creates an agent, pauses and resumes it, and shows what it was refused', async ({ page, account, cli }) => {
  void account;
  await apply(page, webManifest('blog'));
  const endpoint = 'https://mcp.example.com/api/v1/mcp';
  await rewrite(page, '/api/v1/system/status', data => { data.mcp_url = endpoint; });
  await page.goto('/dashboard/agents');
  await page.getByRole('link', { name: 'New agent', exact: true }).click();
  await expect(page).toHaveURL(/\/dashboard\/agents\/new$/);

  // Hosted web app presets link to connector/plugin settings instead of creating a token.
  await page.getByRole('button', { name: /Claude\s+Connect from claude\.ai/ }).click();
  await expect(page.locator('.wizard-head h2')).toBeFocused();
  await expect(page.getByRole('radio', { name: /Private network/ })).toHaveCount(0);
  await expect(page.locator('.wizard-card .secret-box')).toHaveText(endpoint);
  await expect(page.getByRole('link', { name: 'Open claude.ai connectors' })).toHaveAttribute(
    'href',
    'https://claude.ai/settings/connectors',
  );
  await page.getByRole('button', { name: 'Back', exact: true }).click();
  await expect(page.locator('.wizard-head h2')).toBeFocused();

  await page.getByRole('button', { name: /ChatGPT/ }).click();
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  await page.getByRole('button', { name: 'Copy verification prompt' }).click();
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toContain('get_effective_grants');
  await expect(page.getByRole('link', { name: 'Open ChatGPT Plugins' })).toHaveAttribute(
    'href',
    'https://chatgpt.com/plugins',
  );
  await page.getByRole('button', { name: 'Back', exact: true }).click();

  // CLI preset shows the OAuth command without a bearer header.
  const card = page.locator('.wizard-card');
  await page.getByRole('button', { name: /Claude Code/ }).click();
  await expect(card.locator('.secret-box')).toHaveText(
    `claude mcp add --transport http piqueld ${new URL(page.url()).origin}/api/v1/mcp`,
  );
  await card.getByRole('radio', { name: /Public URL/ }).check();
  await expect(card.locator('.secret-box')).toHaveText(`claude mcp add --transport http piqueld ${endpoint}`);
  await page.getByRole('button', { name: 'Back', exact: true }).click();

  // Secondary manual token flow walks through Access -> Details -> Token.
  await page.getByRole('button', { name: 'Create a token manually', exact: true }).click();
  // Only the permissions and presets agents may hold are offered.
  await expect(card.getByText('apps:read', { exact: true })).toBeVisible();
  await expect(card.getByText('admin', { exact: true })).toHaveCount(0);
  await expect(card.getByText('secrets:write', { exact: true })).toHaveCount(0);
  await expect(card.getByLabel('Preset').locator('option')).toHaveText(['Choose a preset…', 'read-only', 'deploy', 'developer']);
  await card.getByRole('button', { name: 'Continue', exact: true }).click();

  await expect(card.getByLabel('Expires in days', { exact: true })).toHaveValue('30');
  await card.getByLabel('Agent name', { exact: true }).fill('claude');

  // Hold /api/v1/auth/manage briefly to assert step controls stay disabled while in flight.
  let releaseCreate!: () => void;
  const held = new Promise<void>(resolve => { releaseCreate = resolve; });
  await page.route('**/api/v1/auth/manage', async route => {
    await held;
    await route.continue();
  }, { times: 1 });
  await card.getByRole('button', { name: 'Create agent', exact: true }).click();
  await expect(card.getByRole('button', { name: 'Edit access', exact: true })).toBeDisabled();
  await expect(page.locator('.wizard-step-btn')).toBeDisabled();
  await expect(card.getByRole('button', { name: 'Back', exact: true })).toBeDisabled();
  releaseCreate();

  await expect(card.getByRole('heading', { name: 'Agent token created' })).toBeVisible();
  const token = (await card.locator('.secret-box').first().innerText()).trim();
  expect(token).toMatch(/^pqd_/);
  await expect(card.locator('.secret-box').nth(1)).toHaveText(`${new URL(page.url()).origin}/api/v1/mcp`);
  await card.getByRole('button', { name: 'Done', exact: true }).click();
  await expect(page).toHaveURL(/\/dashboard\/agents$/);
  const listed = await cli.run(['app', 'list'], token);
  expect(listed.code, listed.stderr).toBe(0);

  const row = page.getByRole('list', { name: 'Agents' }).getByRole('listitem');
  await expect(row).toContainText('Active');
  await expect(row.getByTitle('Owner')).toHaveText('You');
  await row.getByRole('link', { name: 'claude', exact: true }).click();
  const head = page.locator('.detail-head');
  await head.getByRole('button', { name: 'Pause', exact: true }).click();
  await expect(head).toContainText('Paused');
  const refused = await cli.run(['app', 'list'], token);
  expect(refused.code).not.toBe(0);

  await page.getByRole('tablist', { name: 'Agent sections' }).getByRole('tab', { name: 'Activity', exact: true }).click();
  const activity = page.getByRole('region', { name: 'Activity' });
  await expect(activity.getByRole('row').filter({ hasText: 'Denied' })).toHaveCount(1);

  await head.getByRole('button', { name: 'Resume', exact: true }).click();
  await expect(head).toContainText('Active');
  const resumed = await cli.run(['app', 'list'], token);
  expect(resumed.code, resumed.stderr).toBe(0);
});

test('a missing public MCP hostname can be set up from the client wizard', async ({ page, account }) => {
  void account;
  await page.goto('/dashboard/agents/new');
  await page.getByRole('button', { name: /ChatGPT/ }).click();
  const card = page.locator('.wizard-card');
  await expect(card.getByRole('heading', { name: 'Public MCP connection' })).toBeVisible();
  await expect(card.getByRole('link', { name: 'ChatGPT setup and troubleshooting' })).toBeVisible();
  await expect(card.getByRole('link', { name: 'Open ChatGPT Plugins' })).toHaveCount(0);
  await expect(card.getByRole('button', { name: 'Copy verification prompt' })).toHaveCount(0);
  await expect(card.getByRole('link', { name: 'View agents' })).toHaveAttribute('href', '/dashboard/agents');
  await expect(card.locator('.secret-box')).toHaveCount(0);
  await expect(card.getByRole('button', { name: 'Set webhook hostname' })).toHaveCount(0);
  await card.getByRole('button', { name: 'Set MCP hostname' }).click();
  const dialog = page.getByRole('dialog', { name: 'Public MCP hostname' });
  await dialog.getByLabel('MCP hostname', { exact: true }).fill('assistant.example.com');
  await expect(dialog).toContainText('https://assistant.example.com/api/v1/mcp');
  await page.keyboard.press('Escape');
  await expect(card.getByRole('radio', { name: /Private network/ })).toHaveCount(0);
  await expect(card.getByText('Use the dashboard address')).toHaveCount(0);

  const endpoint = 'https://assistant.example.com/api/v1/mcp';
  await rewrite(page, '/api/v1/system/status', data => { data.mcp_url = endpoint; });
  await page.reload();
  await expect(card.getByRole('heading', { name: 'Connect ChatGPT' })).toBeVisible();
  await expect(card.locator('.secret-box')).toHaveText(endpoint);
  await card.getByRole('button', { name: 'Back', exact: true }).click();
  await expect(page).toHaveURL(/\/dashboard\/agents\/new$/);
  await page.reload();
  await expect(card.getByRole('button', { name: /ChatGPT/ })).toBeVisible();
});
