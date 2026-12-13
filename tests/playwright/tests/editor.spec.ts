import {
  test, expect, apply, auth, call, card, cancelDialog, confirmDialog, confirmNext, deploymentRows, deploymentTab, head, openDeployment, proof, webManifest,
  applicationTab, environmentTab, serviceTab, title, invite, type Ceremony,
} from '../fixtures.js';
import type { Page } from '@playwright/test';

/** Save buttons exist for every settings group; only the edited group's is shown. */
const visible = (page: Page, name: string) => page.getByRole('button', { name, exact: true }).locator('visible=true');

async function createApplication(page: Page, name = 'browser-test') {
  await page.goto('/dashboard/applications');
  await page.getByRole('button', { name: 'New application', exact: true }).click();
  await page.getByLabel('Application name', { exact: true }).fill(name);
  await page.getByRole('button', { name: 'Create application', exact: true }).click();
  await expect(page).toHaveURL(/\/dashboard\/applications\/[^/]+$/);
  await expect(title(page)).toHaveText(name);
}
async function addService(page: Page, name: string, image: string) {
  await applicationTab(page, 'Services').click();
  await page.getByRole('button', { name: 'Add service', exact: true }).first().click();
  const dialog = page.getByRole('dialog', { name: 'Add service' });
  await dialog.getByLabel('Service name', { exact: true }).fill(name);
  await dialog.getByLabel('Container image', { exact: true }).fill(image);
  await dialog.getByRole('button', { name: 'Add service', exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(page.locator('a.list-row', { hasText: name })).toContainText(image);
}
async function save(page: Page) {
  await visible(page, 'Save changes').click();
  await expect(page.getByText('Saved.', { exact: true })).toBeVisible();
  await expect(visible(page, 'Save changes')).toHaveCount(0);
}

test('creates an application, saves a rename, and retains it after reload', async ({ page, account }) => {
  void account;
  await createApplication(page);
  await page.getByRole('button', { name: 'Rename application', exact: true }).click();
  await page.getByLabel('Application name', { exact: true }).fill('renamed-application');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(title(page)).toHaveText('renamed-application');
  await page.reload();
  await expect(title(page)).toHaveText('renamed-application');
  await page.goto('/dashboard/applications');
  const row = page.locator('a.list-row', { hasText: 'renamed-application' });
  await expect(row).toContainText('Not deployed');
  await expect(row).toContainText('Never deployed');
});

test('adds a service and edits it on the service page', async ({ page, account }) => {
  void account;
  await createApplication(page);
  await addService(page, 'web', 'nginx:1.27');
  const row = page.locator('a.list-row', { hasText: 'web' });
  await expect(row).toContainText('1 replica');
  await row.click();
  await expect(page).toHaveURL(/\/services\/web$/);
  await expect(title(page)).toHaveText('web');
  await expect(visible(page, 'Save changes')).toHaveCount(0);
  await page.getByRole('button', { name: 'Show Source & scaling', exact: true }).click();
  await page.getByLabel('Replicas', { exact: true }).fill('3');
  await expect(visible(page, 'Save changes')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Remove service', exact: true })).toBeDisabled();
  await save(page);
  await expect(page.getByRole('button', { name: 'Remove service', exact: true })).toBeEnabled();
  await page.reload();
  await page.getByRole('button', { name: 'Show Source & scaling', exact: true }).click();
  await expect(page.getByLabel('Replicas', { exact: true })).toHaveValue('3');
  await serviceTab(page, 'Configuration').click();
  await page.getByRole('button', { name: 'Show Environment', exact: true }).click();
  await page.getByRole('button', { name: 'Add variable', exact: true }).click();
  await page.getByLabel('Key', { exact: true }).fill('PORT');
  await page.getByLabel('Value', { exact: true }).fill('8080');
  await save(page);
  // A section's draft compares only its own fields, also after another section saved.
  await serviceTab(page, 'Image & process').click();
  await page.getByLabel('Replicas', { exact: true }).fill('4');
  await page.getByRole('button', { name: 'Hide Source & scaling' }).click();
  await expect(page.locator('.service-group').filter({ hasText: 'Source & scaling' })).toContainText('Unsaved edits');
  await serviceTab(page, 'Configuration').click();
  await page.getByLabel('Value', { exact: true }).fill('9090');
  await visible(page, 'Save changes').click();
  await expect(visible(page, 'Save changes')).toHaveCount(0);
  await serviceTab(page, 'Image & process').click();
  await page.getByRole('button', { name: 'Show Source & scaling' }).click();
  await expect(page.getByLabel('Replicas', { exact: true })).toHaveValue('4');
  await page.getByLabel('Replicas', { exact: true }).fill('3');
  await expect(visible(page, 'Save changes')).toHaveCount(0);
  await page.locator('.breadcrumb').getByRole('link', { name: 'browser-test', exact: true }).click();
  await expect(page.locator('a.list-row', { hasText: 'web' })).toContainText('3 replicas');
});

test('renames a service from its page and opens the renamed page', async ({ page, account }) => {
  void account;
  await createApplication(page);
  await addService(page, 'web', 'nginx:1.27');
  await page.locator('a.list-row', { hasText: 'web' }).click();
  // Renaming remounts the page, so other unsaved edits block it.
  const rename = page.getByRole('button', { name: 'Rename service', exact: true });
  await page.getByRole('button', { name: 'Show Source & scaling', exact: true }).click();
  await page.getByLabel('Replicas', { exact: true }).fill('3');
  await expect(rename).toBeDisabled();
  await visible(page, 'Discard').click();
  await rename.click();
  await page.getByLabel('Service name', { exact: true }).fill('frontend');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(page).toHaveURL(/\/services\/frontend$/);
  await expect(title(page)).toHaveText('frontend');
  await page.reload();
  await expect(title(page)).toHaveText('frontend');
});

test('mounts an inline file whose content is kept verbatim', async ({ page, account }) => {
  void account;
  await createApplication(page);
  await addService(page, 'web', 'nginx:1.27');
  await page.locator('a.list-row', { hasText: 'web' }).click();
  await serviceTab(page, 'Configuration').click();
  await page.getByRole('button', { name: 'Show Files', exact: true }).click();
  await page.getByRole('button', { name: 'Add file', exact: true }).click();
  await page.getByLabel('Container path', { exact: true }).fill('/etc/prometheus/prometheus.yml');
  await page.getByLabel('Mode', { exact: true }).fill('0640');
  await page.getByLabel('Content', { exact: true }).fill('target: ${{ vars.missing }} {{ .x }}');
  await save(page);
  await page.reload();
  await serviceTab(page, 'Configuration').click();
  await page.getByRole('button', { name: 'Show Files', exact: true }).click();
  await expect(page.getByLabel('Mode', { exact: true })).toHaveValue('0640');
  await expect(page.getByLabel('Content', { exact: true })).toHaveValue('target: ${{ vars.missing }} {{ .x }}');
});

test('hardens a service with a numeric user and the security flags', async ({ page, account }) => {
  void account;
  await createApplication(page);
  await addService(page, 'web', 'nginx:1.27');
  await page.locator('a.list-row', { hasText: 'web' }).click();
  await serviceTab(page, 'Security').click();
  await page.getByRole('button', { name: 'Show Security', exact: true }).click();
  const user = page.getByLabel('User (uid or uid:gid)', { exact: true });
  await user.fill('nginx');
  await visible(page, 'Save changes').click();
  await expect(page.getByText('User must be a numeric user ID', { exact: false })).toBeVisible();
  await user.fill('101:101');
  await page.getByLabel('Read-only root filesystem, with a writable /tmp in memory', { exact: true }).check();
  await page.getByLabel('Block new privileges, such as through sudo', { exact: true }).check();
  await save(page);
  await page.reload();
  await serviceTab(page, 'Security').click();
  await page.getByRole('button', { name: 'Show Security', exact: true }).click();
  await expect(user).toHaveValue('101:101');
  await expect(page.getByLabel('Read-only root filesystem, with a writable /tmp in memory', { exact: true })).toBeChecked();
  await expect(page.getByLabel('Drop every Linux capability', { exact: true })).not.toBeChecked();
  await expect(page.getByLabel('Block new privileges, such as through sudo', { exact: true })).toBeChecked();
});

test('saves volumes and routes, previews the plan, and records a deployment', async ({ page, account }) => {
  void account;
  await createApplication(page);
  await addService(page, 'web', 'nginx:1.27');
  await applicationTab(page, 'Services').click();
  await page.getByRole('button', { name: 'Add volume', exact: true }).click();
  const volumeDialog = page.getByRole('dialog', { name: 'Add volume' });
  await volumeDialog.getByLabel('Volume name', { exact: true }).fill('data');
  await volumeDialog.getByRole('button', { name: 'Add volume', exact: true }).click();
  await expect(volumeDialog).toBeHidden();
  const volume = page.getByRole('list', { name: 'Named volumes' }).getByRole('listitem');
  await expect(volume).toContainText('data');
  await expect(volume).toContainText('not mounted');
  // Renaming starts from the saved name, and removing confirms first.
  await volume.getByRole('button', { name: 'Edit', exact: true }).click();
  const renameDialog = page.getByRole('dialog', { name: 'Edit volume' });
  await expect(renameDialog.getByLabel('Volume name', { exact: true })).toHaveValue('data');
  await renameDialog.getByLabel('Volume name', { exact: true }).fill('uploads');
  await renameDialog.getByRole('button', { name: 'Save volume', exact: true }).click();
  await expect(renameDialog).toBeHidden();
  await expect(volume).toContainText('uploads');
  await volume.getByRole('button', { name: 'Remove', exact: true }).click();
  await confirmDialog(page, 'Remove volume', 'Remove this volume');
  await expect(volume).toHaveCount(0);
  await page.getByRole('button', { name: 'Add volume', exact: true }).click();
  await volumeDialog.getByLabel('Volume name', { exact: true }).fill('data');
  await volumeDialog.getByRole('button', { name: 'Add volume', exact: true }).click();
  await expect(volumeDialog).toBeHidden();
  await applicationTab(page, 'Networking').click();
  await page.getByRole('button', { name: 'Add route', exact: true }).click();
  const routeDialog = page.getByRole('dialog', { name: 'Add route' });
  await routeDialog.getByLabel('Hostname', { exact: true }).fill('shop.example.com');
  await routeDialog.getByLabel('Name', { exact: true }).fill('shop');
  await routeDialog.getByRole('combobox', { name: 'Service', exact: true }).selectOption('web');
  await routeDialog.getByLabel('HTTP port', { exact: true }).fill('8080');
  await routeDialog.getByRole('button', { name: 'Add route', exact: true }).click();
  await expect(routeDialog).toBeHidden();
  const route = page.getByRole('list', { name: 'Routes' }).getByRole('listitem');
  await expect(route).toContainText('shop.example.com');
  await expect(route).toContainText('to service web, port 8080');
  await page.reload();
  await applicationTab(page, 'Networking').click();
  await expect(route).toContainText('shop.example.com');
  // Editing starts from the saved route.
  await route.getByRole('button', { name: 'Edit', exact: true }).click();
  const editDialog = page.getByRole('dialog', { name: 'Edit route' });
  await expect(editDialog.getByLabel('Name', { exact: true })).toHaveValue('shop');
  await editDialog.getByRole('button', { name: 'Close dialog' }).click();

  await applicationTab(page, 'Overview').click();
  await page.getByRole('button', { name: 'New environment', exact: true }).click();
  const creator = page.getByRole('dialog', { name: 'Create environment' });
  await creator.getByLabel('Environment name', { exact: true }).fill('staging');
  // Read the refusal as it passes through, since the browser need not keep
  // its body once the dashboard has handled it.
  let conflict: { status: number; body: unknown } | undefined;
  const creation = /\/environments(?:\?|$)/;
  await page.route(creation, async route => {
    if (route.request().method() !== 'POST') {
      return route.fallback();
    }
    const response = await route.fetch();
    conflict = { status: response.status(), body: await response.json() };
    await route.fulfill({ response });
  });
  await creator.getByRole('button', { name: 'Create environment', exact: true }).click();
  await expect.poll(() => conflict).toMatchObject({
    status: 409,
    body: { code: 'hostname_conflict', details: { hostname: 'shop.example.com', environment: 'production' } },
  });
  await page.unroute(creation);
  await expect(creator).toContainText('is reserved by environment production of this application');
  await expect(creator).toContainText('give each environment its own hostname');
  await creator.getByRole('button', { name: 'Close dialog' }).click();

  await page.getByRole('button', { name: 'Preview', exact: true }).click();
  const preview = page.getByRole('dialog', { name: 'Deployment preview' });
  await expect(preview).toBeVisible();
  await expect(preview).toContainText('volumes.data');
  await expect(preview.getByTitle('services.web.source')).toBeVisible();
  await expect(preview.getByTitle('services.web.command')).toBeHidden();
  await preview.getByText(/Hidden or empty service settings/).click();
  await expect(preview.getByTitle('services.web.command')).toBeVisible();
  await expect(preview).toContainText('Resolve image web');
  await page.setViewportSize({ width: 360, height: 720 });
  expect(await preview.evaluate(dialog => dialog.scrollWidth <= dialog.clientWidth)).toBe(true);
  await page.setViewportSize({ width: 1280, height: 720 });
  await page.keyboard.press('Escape');
  await expect(preview).toBeHidden();

  await page.getByRole('button', { name: 'Preview', exact: true }).click();
  await preview.getByRole('button', { name: 'Deploy to production', exact: true }).click();
  await expect(environmentTab(page, 'Deployments')).toHaveAttribute('aria-selected', 'true');
  await openDeployment(page, deploymentRows(page));
  await deploymentTab(page, 'Details').click();
  await expect(page.getByText('Operation ID', { exact: true })).toBeVisible();
  await deploymentTab(page, 'Snapshot').click();
  await expect(page.getByRole('tabpanel', { name: 'Snapshot' })).toContainText('nginx:1.27');
  await page.goto('/dashboard/');
  await expect(page.getByRole('heading', { name: 'Recent deployments' })).toBeVisible();
  await expect(page.locator('.table', { hasText: 'browser-test' })).toContainText('Requested');
});

test('adds, edits, reorders, and removes jobs in a dialog', async ({ page, account }) => {
  void account;
  await createApplication(page);
  await addService(page, 'web', 'nginx:1.27');
  await applicationTab(page, 'Services').click();
  await expect(page.getByText('No jobs. Deployments roll out services directly.', { exact: true })).toBeVisible();
  const jobs = page.getByRole('list', { name: 'Jobs' }).getByRole('listitem');
  const adding = page.getByRole('dialog', { name: 'Add job' });
  const add = async (name: string, command: string[]) => {
    await page.getByRole('button', { name: 'Add job', exact: true }).click();
    await adding.getByLabel('Name', { exact: true }).fill(name);
    await adding.getByRole('combobox', { name: 'Service', exact: true }).selectOption('web');
    for (const [element, value] of command.entries()) {
      if (element > 0) await adding.getByRole('button', { name: 'Add command element', exact: true }).click();
      await adding.getByLabel('Command element', { exact: true }).nth(element).fill(value);
    }
  };
  await add('seed', ['seed']);
  await adding.getByRole('button', { name: 'Add variable', exact: true }).click();
  await adding.getByLabel('Key', { exact: true }).fill('SEED_PASSWORD_FILE');
  await adding.getByLabel('Value', { exact: true }).fill('/run/secrets/seed');
  await adding.getByRole('button', { name: 'Add secret file', exact: true }).click();
  await adding.getByLabel('Secret name', { exact: true }).fill('seed-password');
  await adding.getByLabel('Container path', { exact: true }).fill('/run/secrets/seed');
  await adding.getByRole('button', { name: 'Add job', exact: true }).click();
  await expect(adding).toBeHidden();
  // A job's fields are in its dialog: its row says what it runs and adds.
  await expect(jobs).toContainText(['on web, up to 300s: seed']);
  await expect(jobs).toContainText(['adds SEED_PASSWORD_FILE=/run/secrets/seed, secret seed-password at /run/secrets/seed']);

  // A refused job keeps the dialog open with the reason.
  await add('migrate', ['migrate', '--all']);
  await adding.getByLabel('Timeout (seconds)', { exact: true }).fill('');
  await adding.getByRole('button', { name: 'Add job', exact: true }).click();
  await expect(adding.getByRole('alert')).toContainText('Job timeout must be a whole number of seconds');
  await adding.getByLabel('Timeout (seconds)', { exact: true }).fill('60');
  await adding.getByLabel('Stop service first', { exact: true }).check();
  await adding.getByRole('button', { name: 'Add job', exact: true }).click();
  await expect(adding).toBeHidden();
  await expect(jobs).toHaveCount(2);

  // Moving a job saves the new order at once. Until it is saved the rows may
  // be about to change places, so their Edit and Remove wait.
  let release!: () => void;
  const held = new Promise<void>(resolve => { release = resolve; });
  const saving = (url: URL) => url.pathname.startsWith('/api/v1/applications/');
  await page.route(saving, async route => {
    if (route.request().method() !== 'GET') await held;
    await route.continue();
  });
  await jobs.nth(1).getByRole('button', { name: 'Move up', exact: true }).click();
  await expect(jobs.nth(0).getByRole('button', { name: 'Edit', exact: true })).toBeDisabled();
  await expect(jobs.nth(0).getByRole('button', { name: 'Remove', exact: true })).toBeDisabled();
  release();
  await expect(jobs.nth(0)).toContainText('on web, up to 60s: migrate --all');
  await expect(jobs.nth(0).getByRole('button', { name: 'Edit', exact: true })).toBeEnabled();
  await page.unroute(saving);
  await expect(jobs.nth(0).getByRole('button', { name: 'Move up', exact: true })).toBeDisabled();
  await expect(jobs.nth(1).getByRole('button', { name: 'Move down', exact: true })).toBeDisabled();
  await page.reload();
  await applicationTab(page, 'Services').click();
  await expect(jobs.nth(0)).toContainText('migrate');
  await expect(jobs.nth(0)).toContainText('stops its service');
  await expect(jobs.nth(1)).toContainText('seed');
  await expect(jobs.nth(1)).not.toContainText('stops its service');

  // Editing starts from the saved job.
  await jobs.nth(1).getByRole('button', { name: 'Edit', exact: true }).click();
  const editing = page.getByRole('dialog', { name: 'Edit job' });
  await expect(editing.getByLabel('Name', { exact: true })).toHaveValue('seed');
  await expect(editing.getByLabel('Timeout (seconds)', { exact: true })).toHaveValue('300');
  await expect(editing.getByLabel('Key', { exact: true })).toHaveValue('SEED_PASSWORD_FILE');
  await expect(editing.getByLabel('Container path', { exact: true })).toHaveValue('/run/secrets/seed');
  await editing.getByLabel('Command element', { exact: true }).fill('seed everything');
  await editing.getByRole('button', { name: 'Save job', exact: true }).click();
  await expect(editing).toBeHidden();
  // A command element holding a space is quoted, since elements are never split.
  await expect(jobs.nth(1)).toContainText("on web, up to 300s: 'seed everything'");

  await jobs.nth(1).getByRole('button', { name: 'Remove', exact: true }).click();
  await confirmDialog(page, 'Remove job', 'Remove this job');
  await expect(jobs).toHaveCount(1);
  await page.reload();
  await applicationTab(page, 'Services').click();
  await expect(jobs).toHaveCount(1);
  await expect(jobs).toContainText(['migrate']);

  await page.getByRole('button', { name: 'Deploy to production', exact: true }).click();
  await openDeployment(page, deploymentRows(page));
  await deploymentTab(page, 'Snapshot').click();
  await expect(page.getByRole('tabpanel', { name: 'Snapshot' })).toContainText('migrate on web, up to 60s: migrate --all');
});

test('declares, changes, and removes generated secrets', async ({ page, account }) => {
  void account;
  await createApplication(page);
  await applicationTab(page, 'Configuration').click();
  await expect(page.getByText('No generated secrets declared.', { exact: true })).toBeVisible();
  const secret = (index: number) => page.locator(`[data-generated-secret="${index}"]`);
  const add = async (index: number, name: string) => {
    await page.getByRole('button', { name: 'Add generated secret', exact: true }).click();
    await secret(index).getByLabel('Secret name', { exact: true }).fill(name);
  };
  await add(0, 'database-password');
  await secret(0).getByLabel('Bytes', { exact: true }).fill('64');
  await secret(0).getByRole('combobox', { name: 'Encoding', exact: true }).selectOption('base64url');
  await add(1, 'signing-key');
  await secret(1).getByRole('combobox', { name: 'Generates', exact: true }).selectOption('rsa');
  await expect(secret(1).getByLabel('Bits', { exact: true })).toHaveValue('3072');
  await expect(secret(1).getByRole('combobox', { name: 'Encoding', exact: true })).toHaveCount(0);
  await save(page);
  await page.reload();
  await applicationTab(page, 'Configuration').click();
  await expect(secret(0).getByLabel('Secret name', { exact: true })).toHaveValue('database-password');
  await expect(secret(0).getByLabel('Bytes', { exact: true })).toHaveValue('64');
  await expect(secret(0).getByRole('combobox', { name: 'Encoding', exact: true })).toHaveValue('base64url');
  await expect(secret(1).getByLabel('Secret name', { exact: true })).toHaveValue('signing-key');
  await expect(secret(1).getByLabel('Bits', { exact: true })).toHaveValue('3072');

  // Validation rejects an out-of-range size and keeps the edit.
  await secret(0).getByLabel('Bytes', { exact: true }).fill('4');
  await visible(page, 'Save changes').click();
  await expect(page.getByRole('alert').getByText(/secret_generator_invalid/)).toBeVisible();
  await visible(page, 'Discard').click();

  await secret(0).getByRole('button', { name: 'Remove', exact: true }).click();
  await save(page);
  await page.reload();
  await applicationTab(page, 'Configuration').click();
  await expect(secret(0).getByLabel('Secret name', { exact: true })).toHaveValue('signing-key');
  await expect(secret(1)).toHaveCount(0);
});

test('a save whose response was lost is retried once and applied once', async ({ page, account }) => {
  void account;
  await createApplication(page);
  const id = page.url().split('/').pop()!;
  const { generation } = await call(page, 'GET', `applications/${id}`);
  // The first attempt reaches the daemon, but its response never arrives.
  const keys: string[] = [];
  await page.route(url => url.pathname === `/api/v1/applications/${id}/name`, async route => {
    keys.push(route.request().headers()['idempotency-key']);
    if (keys.length > 1) return route.continue();
    await route.fetch();
    await route.abort('failed');
  });
  await page.getByRole('button', { name: 'Rename application', exact: true }).click();
  await page.getByLabel('Application name', { exact: true }).fill('renamed-once');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(title(page)).toHaveText('renamed-once');
  await expect(page.getByRole('alert')).toHaveCount(0);
  // The replay carries the same identity, so the daemon answers it without applying it again.
  expect(keys).toHaveLength(2);
  expect(keys[1]).toBe(keys[0]);
  expect(await call(page, 'GET', `applications/${id}`)).toMatchObject({ generation: generation + 1 });
});

test('unsaved edits gate Deploy, links and Back until discarded, but not downloading the manifest', async ({ page, account }) => {
  void account;
  await createApplication(page);
  const editor = page.url();
  const deploy = page.getByRole('button', { name: 'Deploy to production', exact: true });
  const addVariable = async () => {
    await page.getByRole('button', { name: 'Add variable', exact: true }).click();
    await page.getByLabel('Variable name', { exact: true }).fill('kept');
  };
  await applicationTab(page, 'Configuration').click();
  await addVariable();
  await expect(deploy).toBeDisabled();
  await expect(page.getByRole('button', { name: 'Preview', exact: true })).toBeDisabled();
  const dialogs: string[] = [];
  page.on('dialog', dialog => { dialogs.push(dialog.message()); void dialog.dismiss(); });
  const download = page.waitForEvent('download');
  await page.getByRole('link', { name: 'Manifest', exact: true }).click();
  await download;
  expect(dialogs).toEqual([]);
  // Cancelling a link, or Back, keeps the editor's address, with its tab and edits.
  const asked = expect.stringContaining('discard unsaved form edits');
  await page.getByRole('complementary').getByRole('link', { name: 'Applications', exact: true }).click();
  await expect.poll(() => dialogs).toEqual([asked]);
  await expect(page).toHaveURL(`${editor}?tab=configuration`);
  await page.goBack();
  await expect.poll(() => dialogs).toEqual([asked, asked]);
  await expect(page).toHaveURL(`${editor}?tab=configuration`);
  await expect(page.getByLabel('Variable name', { exact: true })).toHaveValue('kept');
  await visible(page, 'Discard').click();
  await expect(deploy).toBeEnabled();
  // Confirming leaves.
  await addVariable();
  page.removeAllListeners('dialog');
  confirmNext(page);
  await page.goBack();
  await expect(page).toHaveURL(/\/dashboard\/applications$/);
});

test('creating rejects an invalid name, and deleting needs confirmation', async ({ page, account }) => {
  void account;
  await page.goto('/dashboard/applications');
  await page.getByRole('button', { name: 'New application', exact: true }).click();
  const creator = page.getByRole('dialog', { name: 'Create application' });
  await creator.getByLabel('Application name', { exact: true }).fill('Not Valid');
  await creator.getByRole('button', { name: 'Create application', exact: true }).click();
  await expect(creator.getByRole('alert')).toBeVisible();
  await expect(page).toHaveURL(/\/dashboard\/applications$/);
  await creator.getByLabel('Application name', { exact: true }).fill('doomed');
  await creator.getByRole('button', { name: 'Create application', exact: true }).click();
  await expect(title(page)).toHaveText('doomed');
  const id = page.url().split('/').pop()!;

  await applicationTab(page, 'Settings').click();
  const remove = page.getByRole('button', { name: 'Delete application', exact: true });
  const deletes: string[] = [];
  page.on('request', request => { if (request.method() === 'DELETE') deletes.push(request.url()); });
  await remove.click();
  await cancelDialog(page);
  await expect(remove).toBeEnabled();
  // It opens without focusing its confirmation, and Escape cancels too.
  const confirmation = page.getByRole('alertdialog', { name: 'Delete application', exact: true });
  await remove.click();
  await expect(confirmation).toBeVisible();
  await expect(confirmation.getByRole('button', { name: 'Delete application', exact: true })).not.toBeFocused();
  await page.keyboard.press('Escape');
  await expect(confirmation).toBeHidden();
  // Leaving the page drops its question.
  await remove.click();
  await expect(confirmation).toBeVisible();
  await page.goBack();
  await expect(page).toHaveURL(/\/dashboard\/applications$/);
  await expect(confirmation).toBeHidden();
  await page.goForward();
  await expect(title(page)).toHaveText('doomed');
  expect(deletes).toEqual([]);
  // Its environments are named, and confirmed with the request.
  const deleted = page.waitForResponse(response => response.request().method() === 'DELETE' && response.url().includes(`/applications/${id}?`));
  await remove.click();
  await confirmDialog(page, 'Delete application', 'all its environments (production)');
  expect((await deleted).status()).toBe(202);
  await expect(page).toHaveURL(/\/dashboard\/applications$/);
  expect(await call(page, 'GET', `applications/${id}`)).toMatchObject({ delete_intent: true });
});

test('removes a service from its page, whose address then reports it gone', async ({ page, account }) => {
  void account;
  const image = { type: 'image', image: 'nginx:alpine' };
  const { app } = await apply(page, webManifest('services', { services: [{ name: 'web', source: image }, { name: 'worker', source: image }] }));
  await page.goto(`/dashboard/applications/${app}/services/web`);
  const remove = page.getByRole('button', { name: 'Remove service', exact: true });
  await remove.click();
  await cancelDialog(page);
  await expect(title(page)).toHaveText('web');
  await remove.click();
  await confirmDialog(page, 'Remove service');
  await expect(page).toHaveURL(url => url.pathname.endsWith(`/applications/${app}`) && url.searchParams.get('tab') === 'services');
  await expect(page.locator('a.list-row')).toHaveText([/^worker/]);
  await page.goBack();
  await expect(page.getByText('Service web is not part of the saved configuration.', { exact: true })).toBeVisible();
  await page.getByRole('link', { name: 'Back to services', exact: true }).click();
  await expect(applicationTab(page, 'Services')).toHaveAttribute('aria-selected', 'true');
});

test('saves exports and imports from the Networking tab, each card on its own', async ({ page, account }) => {
  void account;
  const { app: id } = await apply(page, webManifest('links'));
  await page.goto(`/dashboard/applications/${id}?tab=networking`);
  await page.getByRole('button', { name: 'Add export', exact: true }).click();
  const exporting = page.getByRole('dialog', { name: 'Add export' });
  await exporting.getByRole('combobox', { name: 'Service', exact: true }).selectOption('web');
  await exporting.getByLabel('Applications', { exact: true }).fill(' notes ,, billing ');
  await exporting.getByLabel('Previews too', { exact: true }).check();
  await exporting.getByRole('button', { name: 'Add export', exact: true }).click();
  await expect(exporting).toBeHidden();
  const exported = card(page, 'Exports').getByRole('listitem');
  await expect(exported).toContainText('to notes, billing, and their previews');

  await page.getByRole('button', { name: 'Add import', exact: true }).click();
  const importing = page.getByRole('dialog', { name: 'Add import' });
  await importing.getByLabel('Application', { exact: true }).fill('auth');
  await importing.getByLabel('Service', { exact: true }).fill('api');
  await importing.getByRole('button', { name: 'Add import', exact: true }).click();
  await expect(importing).toBeHidden();
  const imported = card(page, 'Imports').getByRole('listitem');
  await expect(imported).toContainText('api.auth');
  await expect(imported).toContainText('from the same-named environment');

  const { application } = await call(page, 'GET', `applications/${id}`);
  expect(application.spec.exports).toEqual([{ service: 'web', applications: ['notes', 'billing'], previews: true }]);
  // An empty environment reaches the importing environment's namesake.
  expect(application.spec.imports).toEqual([{ application: 'auth', service: 'api' }]);

  // Editing an export starts from what was saved; removing asks first.
  await exported.getByRole('button', { name: 'Edit', exact: true }).click();
  const editing = page.getByRole('dialog', { name: 'Edit export' });
  await expect(editing.getByLabel('Applications', { exact: true })).toHaveValue('notes, billing');
  await editing.getByLabel('Applications', { exact: true }).fill('notes');
  await editing.getByRole('button', { name: 'Save export', exact: true }).click();
  await expect(editing).toBeHidden();
  await expect(exported).toContainText('to notes, and their previews');
  await imported.getByRole('button', { name: 'Remove', exact: true }).click();
  await confirmDialog(page, 'Stop importing');
  await expect(imported).toHaveCount(0);
  const { application: edited } = await call(page, 'GET', `applications/${id}`);
  expect(edited.spec.exports).toEqual([{ service: 'web', applications: ['notes'], previews: true }]);
  expect(edited.spec.imports ?? []).toEqual([]);
});

test('reloading after a change made elsewhere keeps unsaved edits and shows the change', async ({ page, account }) => {
  void account;
  await page.clock.install();
  await createApplication(page);
  const id = page.url().split('/').pop()!;
  await applicationTab(page, 'Configuration').click();
  await page.getByRole('button', { name: 'Add variable', exact: true }).click();
  await page.getByLabel('Variable name', { exact: true }).fill('kept');
  await page.getByLabel('Default value', { exact: true }).fill('value');
  await call(page, 'PUT', `applications/${id}/name?force=true`, { value: 'renamed-elsewhere' });
  // The next dashboard refresh reports it.
  await page.clock.runFor(16_000);
  const reload = page.getByRole('button', { name: 'Reload saved configuration', exact: true });
  await expect(reload).toBeVisible();
  await reload.click();
  await expect(title(page)).toHaveText('renamed-elsewhere');
  await expect(page.getByLabel('Variable name', { exact: true })).toHaveValue('kept');
  await save(page);
});

test('reauthenticates after revocation without losing an unsaved editor draft', async ({ page, account }) => {
  await page.clock.install();
  await createApplication(page);
  await page.getByRole('button', { name: 'Rename application', exact: true }).click();
  await page.getByLabel('Application name', { exact: true }).fill('preserved-draft');
  await auth(page, 'manage', { action: 'revoke_all', user_id: account.id });
  // The dashboard's next refresh detects revocation without an explicit reload.
  await page.clock.runFor(16_000);
  const dialog = page.getByRole('dialog');
  await expect(dialog).toBeVisible();
  await dialog.getByRole('button', { name: 'Sign in with a passkey', exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByLabel('Application name', { exact: true })).toHaveValue('preserved-draft');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(title(page)).toHaveText('preserved-draft');
});

test('signing in as another account after the session expired drops the previous drafts', async ({ page, account }) => {
  await page.clock.install();
  await createApplication(page);
  await page.getByRole('button', { name: 'Rename application', exact: true }).click();
  await page.getByLabel('Application name', { exact: true }).fill('alice-draft');
  const link = await invite(page, [{ permission: 'admin' }]);
  // Keep the invitation alice's session issued.
  await auth(page, 'manage', { action: 'revoke_all', user_id: account.id, cascade: false });
  await page.clock.runFor(16_000);
  const dialog = page.getByRole('dialog');
  await expect(dialog).toBeVisible();
  // Bob registers and signs in elsewhere in this browser, then continues here.
  const ceremony = await auth<Ceremony>(page, 'register/start', {
    invitation: link.split('#invite=')[1], user_id: null, username: 'bob', display_name: '', passkey_name: 'Test',
  });
  await auth(page, 'register/finish', await proof(page, ceremony, true));
  await dialog.getByRole('button', { name: 'Continue', exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await expect(title(page)).toHaveText('browser-test');
  await expect(page.getByLabel('Application name', { exact: true })).toHaveValue('browser-test');
});
