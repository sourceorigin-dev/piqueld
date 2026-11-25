import { test, expect, confirmDialog } from '../fixtures.js';
import { mkdtemp, rm, stat } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

test('repositories are created with a recovery key shown once, checked and removed', async ({ page, account }) => {
  void account;
  const parent = await mkdtemp(join(tmpdir(), 'piqueld-backups-'));
  const directory = join(parent, 'repository');
  try {
    await page.goto('/dashboard/');
    await page.getByRole('link', { name: 'Backups', exact: true }).click();
    await expect(page.getByText('No backup repositories.', { exact: false })).toBeVisible();
    await page.getByRole('button', { name: 'Create repository', exact: true }).click();
    const dialog = page.getByRole('dialog', { name: 'Create backup repository' });
    await dialog.getByRole('textbox', { name: 'Name', exact: true }).fill('local');
    // A relative path is refused in the dialog, before anything is sent.
    await dialog.getByRole('textbox', { name: "Directory on the daemon's host" }).fill('backups');
    await dialog.getByRole('button', { name: 'Create repository', exact: true }).click();
    await expect(dialog.getByRole('alert')).toContainText('must be absolute');
    await dialog.getByRole('textbox', { name: "Directory on the daemon's host" }).fill(directory);
    // While the creation is in flight, another one waits for its key.
    let release!: () => void;
    const held = new Promise<void>(resolve => { release = resolve; });
    await page.route('**/api/v1/backup/repositories/local', async route => {
      await held;
      await route.continue();
    });
    const create = page.getByRole('button', { name: 'Create repository', exact: true });
    await dialog.getByRole('button', { name: 'Create repository', exact: true }).click();
    await expect(dialog).toBeHidden();
    await expect(create).toBeDisabled();
    release();

    const kit = page.getByRole('heading', { name: 'Save the recovery key of local' });
    await expect(kit).toBeVisible();
    await expect(page.locator('.secret-box')).toHaveText(/^[0-9a-f]{64}$/);
    expect((await stat(join(directory, 'config'))).isFile()).toBe(true);
    // Until the key is saved, another creation waits, and leaving, going
    // back or signing out asks first; staying keeps the key, the address and
    // the session.
    await expect(create).toBeDisabled();
    for (const leave of [
      () => page.getByRole('link', { name: 'Accounts', exact: true }).click(),
      () => page.goBack(),
      () => page.getByRole('button', { name: 'Sign out', exact: true }).click(),
    ]) {
      const asked = new Promise<string>(resolve => page.once('dialog', async dialog => {
        resolve(dialog.message());
        await dialog.dismiss();
      }));
      await leave();
      expect(await asked).toContain('recovery key');
      await expect(kit).toBeVisible();
      await expect(page).toHaveURL(/\/dashboard\/backups$/);
    }
    await page.getByRole('button', { name: 'Done', exact: true }).click();
    await expect(kit).toBeHidden();
    await expect(create).toBeEnabled();

    const row = page.getByRole('row', { name: /local/ });
    await expect(row).toContainText(directory);
    await expect(row).toContainText('never');
    await row.getByRole('button', { name: 'Check', exact: true }).click();
    await expect(page.getByText('local passed its check.')).toBeVisible();
    await expect(row).toContainText('passed');

    await row.getByRole('button', { name: 'Remove', exact: true }).click();
    await confirmDialog(page, 'Remove repository', 'its recovery key still opens them');
    await expect(page.getByText('Repository removed; its backups were kept.')).toBeVisible();
    expect((await stat(join(directory, 'config'))).isFile()).toBe(true);
  } finally {
    await rm(parent, { recursive: true, force: true });
  }
});
