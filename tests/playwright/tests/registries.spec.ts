import { test, expect, card as section, confirmDialog } from '../fixtures.js';

test('registry logins are added, listed without their password, and deleted unless configured', async ({ page, account }) => {
  void account;
  await page.goto('/dashboard/settings');
  const card = section(page, 'Registry logins');
  const row = (host: string) => card.getByRole('row').filter({ hasText: host });

  // The configuration file's login is listed, without buttons to change it.
  await expect(row('docker.io')).toContainText('example-hub');
  await expect(row('docker.io')).toContainText('Configuration file');
  await expect(row('docker.io').getByRole('button')).toHaveCount(0);

  await card.getByRole('button', { name: 'Add login', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Registry login' });
  await dialog.getByLabel('Registry', { exact: true }).fill('ghcr.io');
  await dialog.getByLabel('Username', { exact: true }).fill('example-bot');
  await dialog.getByLabel('Password or access token', { exact: true }).fill('hunter2-token');
  await dialog.getByRole('button', { name: 'Save login', exact: true }).click();
  await expect(card).toContainText('Saved the login for ghcr.io.');
  await expect(row('ghcr.io')).toContainText('example-bot');
  await expect(row('ghcr.io')).toContainText('Stored');
  await expect(page.locator('body')).not.toContainText('hunter2');

  await row('ghcr.io').getByRole('button', { name: 'Delete', exact: true }).click();
  await confirmDialog(page, 'Delete login', 'Delete the login for ghcr.io?');
  await expect(card).toContainText('Login deleted.');
  await expect(row('ghcr.io')).toHaveCount(0);
});
