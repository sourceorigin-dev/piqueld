import { mkdtemp, rm } from 'node:fs/promises';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { card, confirmDialog, deploymentRows, environmentTab, expect, openDeployment, register, rewrite } from '../fixtures.js';
import { test, audit, deliveries, destination, environment, errors, manifest, notifications, Piquelctl, shoot, steadyDeployment, telemetryGrant } from './docs.js';

// docs/user/operations: a deployment that fails, what it notifies, the
// audit trail, a telemetry receiver, and a backup repository.
const firstApp = 'user/getting-started/first-app.md';

/** The first application's manifest, named `broken` and running `image`.
 * The fixture's registry lacks `nginx:missing`, so deploying it fails. */
async function broken(image = 'nginx:missing') {
  return (await manifest(firstApp)).replace('name = "hello"', 'name = "broken"').replace('nginx:alpine', image);
}

test('history', async ({ page, cli, account }) => {
  void account;
  // The fake engine fails in a few milliseconds, never the same number:
  // show each step lasting as long every time.
  await rewrite(page, '/api/v1/events', data => {
    for (const event of data.items) event.duration_ms &&= 412;
  });
  await (await Piquelctl.signIn(page, cli)).applyFailing(await broken());
  await errors(page, 2);
  await shoot(page, 'operations/errors', page.locator('article.event').last());
});

test('deployment timeline', async ({ page, cli, account }) => {
  void account;
  // The wait for the service takes longer than usual.
  await steadyDeployment(page, {
    resolving_image: [1_400, 1_600], planning: [200, 200], ensure_network: [300, 300],
    ensure_service: [900, 1_000], wait_for_service: [9_400, 6_200], routing: [400, 400],
  });
  await (await Piquelctl.signIn(page, cli)).apply(await manifest(firstApp));
  await environment(page, 'hello', 'production');
  await environmentTab(page, 'Deployments').click();
  await openDeployment(page, deploymentRows(page).first());
  const timeline = page.getByRole('tabpanel', { name: 'Timeline' });
  // The last step is shown once the timeline arrived.
  await expect(timeline.getByRole('region', { name: 'Step detail' }).getByRole('heading')).toBeVisible();
  await expect(timeline.getByRole('complementary', { name: 'Live events' }).getByRole('listitem').first()).toBeVisible();
  await shoot(page, 'operations/deployment-timeline', timeline);
});

test('notifications', async ({ page, cli, account }) => {
  void account;
  // A Discord channel's webhook, which acknowledges every notification.
  const receiver = createServer((request, response) => {
    request.resume().on('end', () => response.writeHead(204).end());
  });
  await new Promise<void>(done => receiver.listen(0, '127.0.0.1', done));
  try {
    const { port } = receiver.address() as AddressInfo;
    const piquelctl = await Piquelctl.signIn(page, cli);
    await piquelctl.run(['notification', 'set', 'ops', '--kind', 'discord', '--url-stdin'], undefined, `http://127.0.0.1:${port}/webhook\n`);
    await piquelctl.run(['notification', 'test', 'ops']);
    await piquelctl.applyFailing(await broken());
    await piquelctl.apply(await broken('nginx:alpine'));
    await notifications(page, 2);
    await shoot(page, 'operations/notifications', deliveries(page));
  } finally {
    receiver.close();
  }
});

test('destination', async ({ page, cli, account }) => {
  void account;
  const piquelctl = await Piquelctl.signIn(page, cli);
  await piquelctl.apply((await manifest(firstApp)).replace('name = "hello"', 'name = "shop"'), false);
  // The guide's example, on a new Discord destination.
  await piquelctl.run([
    'notification', 'set', 'ops', '--kind', 'discord', '--url-stdin',
    '--categories', 'deployment_failures,recovery',
    '--apps', 'shop',
    '--message', 'deployment_failures=<@&123456789012345678>',
  ], undefined, 'https://discord.example/webhook\n');
  await shoot(page, 'operations/destination', await destination(page, 'ops'));
  await piquelctl.run(['notification', 'set', 'ops', '--kind', 'slack', '--url-stdin'], undefined, 'https://slack.example/webhook\n');
  await shoot(page, 'operations/slack', await destination(page, 'ops'));
});

test('telemetry', async ({ page, cli, account }) => {
  void account;
  const service = await manifest('user/operations/telemetry.md', 'Receive telemetry in an application');
  const header = (await manifest(firstApp)).split('[[spec.services]]')[0]!.replace('name = "hello"', 'name = "collector"');
  await (await Piquelctl.signIn(page, cli)).apply(header + service, false);
  await shoot(page, 'operations/telemetry-grant', await telemetryGrant(page, 'collector', 'production'));
});

test('audit', async ({ page, daemon, cli, passkeys }) => {
  void passkeys;
  // Not the `account` fixture, which confirms its passkey too: the trail
  // shows the guide's one confirmation, before creating piquelctl's token.
  await register(page, daemon.setup, 'alice');
  const piquelctl = await Piquelctl.signIn(page, cli);
  await piquelctl.apply(await manifest(firstApp));
  await piquelctl.run(['audit', '--limit', '3']);
  await audit(page);
  await shoot(page, 'operations/audit', page.getByRole('table'));
});

test('settings', async ({ page, account }) => {
  void account;
  await page.goto('/dashboard/settings?tab=retention');
  await page.getByRole('button', { name: 'Edit Application events (days)' }).click();
  const days = page.getByRole('textbox', { name: 'Application events (days)', exact: true });
  await days.fill('30');
  // Keeping fewer days of history asks first.
  await days.press('Enter');
  await confirmDialog(page, 'Keep less history');
  const history = card(page, 'History');
  await expect(history).toContainText('Default: 90');
  await shoot(page, 'operations/settings', history);
});

test('updates', async ({ page, account }) => {
  void account;
  await rewrite(page, '/api/v1/system/updates', data => {
    data.current = { number: '0.2.0' };
    data.install = 'script';
    data.available = true;
    data.release_notes = [
      { version: { number: '0.3.0' }, sections: [
        { heading: 'Highlights', changes: ['Slack alerts: Send deployment alerts to Slack.'] },
        { heading: 'Backups', changes: ['Restore a backup from the Updates dialog.'] },
        { heading: 'Other fixes and performance improvements · 1', changes: [] },
      ], changelog: [
        'feat(ui): send deployment alerts to Slack (#1042)',
        'feat(ui): restore a backup from the Updates dialog (#1051)',
        'fix(server): retry a failed backup upload (#1057)',
      ] },
      { version: { number: '0.2.1' }, sections: [
        { changes: ['Retry failed update checks sooner.'] },
      ] },
    ];
    data.checked_at_ms = Date.now();
    data.latest = {
      version: { number: '0.3.0' },
      notes_url: 'https://github.com/sourceorigin-dev/piqueld/releases/tag/v0.3.0',
      archive_url: '', archive_sha256: '',
    };
  });
  await page.goto('/dashboard/applications');
  await page.getByRole('button', { name: /Update available/ }).click();
  await expect(page.getByRole('button', { name: 'Update', exact: true })).toBeVisible();
  await expect(page.getByRole('heading', { name: 'Highlights' })).toBeVisible();
  await expect(page.getByText('Full changelog')).toBeVisible();
  await shoot(page, 'operations/updates');
});

test('telemetry collector', async ({ page, account }) => {
  void account;
  await rewrite(page, '/api/v1/system/telemetry/export', data => {
    Object.assign(data, { endpoint: 'https://otel.example.com:4317', source: 'changed', stored: true, headers: true });
  });
  await page.goto('/dashboard/settings?tab=connections');
  const collector = card(page, 'Telemetry collector');
  await expect(collector.getByText('https://otel.example.com:4317')).toBeVisible();
  await shoot(page, 'operations/telemetry-collector', collector, collector);
});

test('backup repositories', async ({ page, account }) => {
  void account;
  // The guide's directory in place of this run's temporary one; `shoot`
  // steadies the random recovery key like any other digest.
  const shown = '/mnt/backup/piqueld';
  await rewrite(page, '/api/v1/backup/repositories', data => {
    for (const repository of data as unknown as { location: { path: string } }[]) repository.location.path = shown;
  });
  await page.route(url => url.pathname === '/api/v1/backup/repositories/local', async route => {
    if (route.request().method() !== 'POST') return route.continue();
    const response = await route.fetch();
    const body = await response.json();
    body.data.repository.location.path = shown;
    await route.fulfill({ response, json: body });
  });
  const parent = await mkdtemp(join(tmpdir(), 'piqueld-backups-'));
  try {
    await page.goto('/dashboard/backups');
    await page.getByRole('button', { name: 'Create repository', exact: true }).click();
    const dialog = page.getByRole('dialog', { name: 'Create backup repository' });
    await dialog.getByRole('textbox', { name: 'Name', exact: true }).fill('local');
    const directory = dialog.getByRole('textbox', { name: "Directory on the daemon's host" });
    await directory.fill(shown);
    await shoot(page, 'operations/backup-repository-form', dialog);
    await directory.fill(join(parent, 'piqueld'));
    await dialog.getByRole('button', { name: 'Create repository', exact: true }).click();
    await expect(page.getByRole('heading', { name: 'Save the recovery key of local' })).toBeVisible();
    const repositories = card(page, 'Repositories');
    await expect(repositories).toContainText(shown);
    await shoot(page, 'operations/backup-repositories', repositories);
  } finally {
    await rm(parent, { recursive: true, force: true });
  }
});
