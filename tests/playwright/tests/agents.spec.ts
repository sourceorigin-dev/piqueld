import { apply, expect, test, webManifest } from '../fixtures.js';

test('the dashboard creates an agent, pauses and resumes it, and shows what it was refused', async ({ page, account, cli }) => {
  void account;
  await apply(page, webManifest('blog'));
  await page.goto('/dashboard/agents');
  await page.getByRole('button', { name: 'New agent', exact: true }).click();
  const form = page.getByRole('dialog', { name: 'New agent' });
  // Only the permissions and presets agents may hold are offered.
  await expect(form.getByText('apps:read', { exact: true })).toBeVisible();
  await expect(form.getByText('admin', { exact: true })).toHaveCount(0);
  await expect(form.getByText('secrets:write', { exact: true })).toHaveCount(0);
  await expect(form.getByLabel('Preset').locator('option')).toHaveText(['Choose a preset…', 'read-only', 'deploy', 'developer']);
  await expect(form.getByLabel('Expires in days', { exact: true })).toHaveValue('30');
  await form.getByLabel('Agent name', { exact: true }).fill('claude');
  await form.getByRole('button', { name: 'Create agent', exact: true }).click();

  const connect = page.getByRole('dialog', { name: 'Connect your agent' });
  const token = (await connect.locator('.secret-box').first().innerText()).trim();
  expect(token).toMatch(/^pqd_/);
  await expect(connect.locator('.secret-box').last()).toHaveText(
    `claude mcp add --transport http piqueld ${new URL(page.url()).origin}/api/v1/mcp --header "Authorization: Bearer ${token}"`);
  await connect.getByRole('button', { name: 'Done', exact: true }).click();
  await expect(connect).toBeHidden();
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
