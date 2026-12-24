import { test, expect, rewrite } from '../fixtures.js';

const pages: [string, string][] = [
  ['Applications', 'Applications'],
  ['Builds', 'Builds'],
  ['Events', 'Events'],
  ['Errors', 'Errors'],
  ['Analytics', 'Analytics'],
  ['Notifications', 'Notifications'],
  ['Daemon status', 'Daemon status'],
  ['Settings', 'Settings'],
  ['Accounts', 'Accounts'],
  ['Overview', 'Overview'],
];

test('the sidebar reaches every page and shows the account and daemon connection', async ({ page, account }) => {
  await page.goto('/dashboard/');
  const sidebar = page.getByRole('complementary');
  await expect(sidebar.locator('.user-name')).toHaveText(account.username);
  await expect(sidebar.locator('.connection')).toHaveText('Reachable');
  for (const [link, heading] of pages) {
    await sidebar.getByRole('link', { name: link, exact: true }).click();
    await expect(page.getByRole('heading', { level: 1, name: heading, exact: true })).toBeVisible();
    await expect(sidebar.getByRole('link', { name: link, exact: true })).toHaveAttribute('aria-current', 'page');
  }
  await expect(page.getByRole('heading', { name: 'System status', exact: true })).toBeVisible();
  await expect(page.locator('.status-row', { hasText: 'piqueld daemon' })).toContainText('Reachable');
  await page.goto('/dashboard/missing');
  await expect(page.getByRole('heading', { name: 'Page not found', exact: true })).toBeVisible();
  await page.getByRole('link', { name: 'Back to overview', exact: true }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'Overview', exact: true })).toBeVisible();
});

test('daemon status runs the installation checks', async ({ page, account }) => {
  void account;
  await page.goto('/dashboard/system');
  await expect(page.getByRole('heading', { name: 'Installation checks', exact: true })).toBeVisible();
  const backups = page.locator('.status-row', { hasText: 'Backups' });
  await expect(backups).toContainText('Unconfigured');
  await expect(backups).toContainText('Next step: Copy the data directory, including secrets.key, off the host');
  const publicUrl = page.locator('.status-row', { hasText: 'Public URL' });
  await expect(publicUrl).toContainText('Degraded');
  await expect(publicUrl.locator('code')).toHaveText('piquelctl addresses move-dashboard --tailscale');
});

test('dashboard navigation stays locked through a restart and returns after a failed update', async ({ page, account }) => {
  void account;
  const started = Date.now();
  let failed = false;
  await rewrite(page, '/api/v1/system/updates', data => {
    data.run = {
      action: 'update', started_at_ms: started,
      ...(failed
        ? { state: 'failed', message: 'Rolled back to the previous build.' }
        : { state: 'running', phase: 'restarting' }),
    };
  });
  await page.goto('/dashboard/auth');
  await page.getByRole('link', { name: 'Open dashboard' }).click();
  const dialog = page.getByRole('dialog', { name: 'piqueld updates' });
  await expect(dialog.getByText('Keep this page open.')).toBeVisible();
  await page.goBack();
  await expect(page).toHaveURL(/\/dashboard\/$/);
  await page.keyboard.press('Escape');
  await page.keyboard.press('Escape');
  await expect(dialog).toBeVisible();
  const applications = page.locator('nav a[href="/dashboard/applications"]');
  await applications.focus();
  await expect(applications).not.toBeFocused();
  failed = true;
  await expect(dialog.getByRole('alert')).toContainText('Rolled back');
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await applications.click();
  await expect(page).toHaveURL(/\/dashboard\/applications$/);
});
