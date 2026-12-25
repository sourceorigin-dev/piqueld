import { test, expect, cancelDialog, confirmDialog, apiRequest, card, invite, register, rewrite } from '../fixtures.js';

test('settings edit one value at a time and confirm shorter retention before saving', async ({ page, account }) => {
  void account;
  await page.goto('/dashboard/settings?tab=retention');
  const tab = async (name: string) => {
    await page.getByRole('tab', { name, exact: true }).click();
    await expect(page).toHaveURL(new RegExp(`tab=${name.toLowerCase()}$`));
  };
  const row = (key: string) => page.getByRole('listitem').filter({ hasText: key });
  const dialog = page.getByRole('dialog', { name: 'Edit setting' });
  const edit = async (name: string) => {
    await page.getByRole('button', { name: `Edit ${name},` }).click();
    const field = dialog.getByRole('textbox', { name, exact: true });
    await expect(field).toBeFocused();
    return field;
  };
  const events = row('retention.event_days');
  const name = 'Application events (days)';
  const reset = events.getByRole('button', { name: 'Reset Application events (days) to its default, 90', exact: true });
  await expect(page.getByRole('textbox')).toHaveCount(0);
  await expect(reset).toBeHidden();
  await page.getByRole('button', { name: 'Find settings' }).click();
  const search = page.getByRole('searchbox');
  await search.fill('event_days');
  await expect(events).toBeVisible();
  await expect(row('retention.audit_days')).toHaveCount(0);
  await search.press('Escape');
  await expect(row('retention.audit_days')).toBeVisible();
  const help = events.getByRole('button', { name: `About ${name}` });
  await help.focus();
  await expect(events.getByRole('tooltip')).toBeVisible();
  await help.press('Escape');
  await expect(events.getByRole('tooltip')).toBeHidden();

  const days = await edit(name);
  await expect(days).toHaveValue('90');
  await days.fill('3');
  await days.blur();
  await expect(dialog).toBeVisible();
  await dialog.getByRole('button', { name: 'Cancel', exact: true }).press('Enter');
  await expect(events.getByRole('button', { name: `Edit ${name}` })).toBeFocused();
  await edit(name);
  await expect(days).toHaveValue('90');
  await days.fill('30');
  await days.press('Enter');
  await cancelDialog(page);
  await expect(days).toHaveValue('30');
  await days.press('Enter');
  await confirmDialog(page, 'Keep less history', 'Change Application events (days) from 90 to 30? That keeps less history');
  await expect(dialog).toBeHidden();
  await expect(events).toContainText('Saved');
  await expect(events).toContainText('Default: 90');
  await reset.press('Enter');
  await expect(events).toContainText('Reset, was 30');
  await expect(reset).toBeHidden();

  const audit = await edit('Audit trail (days)');
  await audit.fill('400');
  await dialog.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(row('retention.audit_days')).toContainText('Default: 365');
  await page.getByRole('button', { name: 'Reset Audit trail (days) to its default, 365', exact: true }).click();
  await confirmDialog(page, 'Keep less history', 'Change Audit trail (days) from 400 to 365?');
  const images = await edit('Deployments kept per environment');
  await images.fill('1');
  await images.press('Enter');
  await confirmDialog(page, 'Keep fewer images', 'Change Deployments kept per environment from 3 to 1? That keeps fewer images');
  await expect(row('images.keep_deployments')).toContainText('Default: 3');

  await tab('General');
  const channel = page.getByRole('button', { name: 'Edit Release channel' });
  await channel.click();
  const choice = dialog.getByRole('combobox', { name: 'Release channel' });
  await choice.selectOption('nightly');
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await channel.click();
  await expect(choice).toHaveValue('stable');
  await page.keyboard.press('Escape');
  const seconds = await edit('Scan interval (seconds)');
  await seconds.fill('0');
  await seconds.press('Enter');
  await expect(dialog).toContainText('Enter a whole number from 1 to 86400.');
  await expect(seconds).toHaveAttribute('aria-invalid', 'true');
  await seconds.press('Escape');
  await expect(dialog).toBeHidden();
  await edit('Scan interval (seconds)');
  await expect(seconds).toHaveValue('60');
  await seconds.fill('120');
  await dialog.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(row('reconciliation.scan_interval_seconds')).toContainText('Default: 60');
  const lifetime = await edit('Longest token lifetime (days)');
  await expect(lifetime).toHaveValue('');
  await lifetime.fill('30');
  await lifetime.press('Enter');
  await expect(row('auth.max_token_days')).toContainText('Default: No limit');
  const general = page.getByRole('tabpanel', { name: 'General' });
  await expect(general.getByRole('link', { name: 'Notifications', exact: true })).toHaveAttribute('href', '/dashboard/notifications');
  await expect(general.getByRole('link', { name: 'Agents', exact: true })).toHaveAttribute('href', '/dashboard/agents');

  await tab('Resources');
  const memory = await edit('Default memory (bytes)');
  await memory.fill('512M');
  await memory.press('Enter');
  await expect(dialog).toContainText('Enter a whole number of at least 1.');
  await memory.press('Escape');
  await expect(row('build.unavailable')).toContainText('Applies only with a build machine');
  const upload = row('snapshots.max_upload_bytes');
  await expect(upload).toContainText('Set in the configuration file');
  await expect(upload).toContainText('134217728');
  await expect(upload.getByRole('button', { name: /^Edit/ })).toHaveCount(0);

  await tab('Networking');
  const traffic = page.getByRole('switch', { name: 'Count traffic', exact: true });
  await row('ingress.traffic').getByText('Count traffic', { exact: true }).click();
  await expect(traffic).not.toBeChecked();
  await expect(row('ingress.traffic')).toContainText('Default: On');
  await page.getByRole('button', { name: 'Reset Count traffic to its default, On', exact: true }).click();
  await expect(traffic).toBeChecked();
  await expect(card(page, 'Addresses')).toBeVisible();

  await tab('Retention');
  await edit(name);
  await days.fill('45');
  expect((await apiRequest(page, 'PUT', 'system/settings/retention.event_days', { value: 120 })).status).toBe(200);
  await expect(days).toHaveValue('45');
  await days.press('Escape');
  const daemonEvents = await edit('Daemon events (days)');
  await daemonEvents.fill('100');
  await daemonEvents.press('Enter');
  await expect(row('retention.daemon_event_days')).toContainText('Saved');
  await expect(events.getByRole('button', { name: `Edit ${name}` })).toHaveText('120');
  await tab('Host');
  const cards = page.getByRole('tabpanel', { name: 'Host' }).getByRole('heading');
  await expect(cards).toHaveText(['Docker', 'Server', 'Tailscale', 'Updates']);
});

test('GitHub sending the browser back opens the Connections tab', async ({ page, account }) => {
  void account;
  // GitHub's return names no tab; the GitHub card, there only on
  // Connections, handles it and then names the tab in the address.
  await page.goto('/dashboard/settings?installation_id=1');
  const connections = page.getByRole('tab', { name: 'Connections', exact: true });
  await expect(connections).toHaveAttribute('aria-selected', 'true');
  await expect(page).toHaveURL(/\/dashboard\/settings\?tab=connections$/);
  // Selecting the shown tab again keeps the card and what it says.
  const saved = page.getByText('Saved the repositories the GitHub App may read.');
  await expect(saved).toBeVisible();
  await connections.click();
  await expect(saved).toBeVisible();
  // Links to the tab's former name still open it.
  await page.goto('/dashboard/settings?tab=integrations');
  await expect(connections).toHaveAttribute('aria-selected', 'true');
  await expect(card(page, 'GitHub')).toBeVisible();
});

test('saving a public hostname follows piqueld through its restart', async ({ page, account }) => {
  void account;
  // The browser plays the daemon's restart: the save answers as piqueld
  // would, then piqueld answers nothing until /health was probed 3 times,
  // and the first read of the addresses afterwards is slow.
  let down = 0;
  let slow = false;
  await page.route('**/health', route => (down > 0 ? (down--, route.abort()) : route.continue()));
  await page.route('**/api/v1/**', async route => {
    if (down > 0) return route.abort();
    if (slow && route.request().url().endsWith('/system/addresses')) {
      slow = false;
      await new Promise(resolve => setTimeout(resolve, 1500));
    }
    return route.fallback();
  });
  await page.route('**/api/v1/system/addresses/mcp', async route => {
    const addresses = (await apiRequest<{ data: object }>(page, 'GET', 'system/addresses')).body.data;
    down = 3;
    slow = true;
    await route.fulfill({
      json: {
        data: {
          addresses: { ...addresses, mcp_hostname: 'mcp.example.com', mcp_hostname_source: 'changed' },
          restart: true,
        },
      },
    });
  });
  await page.goto('/dashboard/settings?tab=networking');
  await page.getByRole('button', { name: 'Set MCP hostname' }).click();
  await page.getByLabel('MCP hostname', { exact: true }).fill('mcp.example.com');
  await page.getByRole('button', { name: 'Save and restart', exact: true }).click();
  const restarting = page.getByRole('dialog', { name: 'Restarting piqueld' });
  await expect(restarting).toContainText('Waiting for piqueld to start again…');
  await expect(page.getByRole('complementary').locator('.connection')).toHaveText('Restarting…');
  await expect(restarting).toContainText('piqueld is back. Reconnecting…', { timeout: 15_000 });
  await expect(restarting).toBeHidden();
  expect(await page.getByText(/refresh failed/i).locator('visible=true').count()).toBe(0);
  await expect(page.getByText('Saved. piqueld restarted with the change.').locator('visible=true')).toBeVisible();
  await expect(page.getByRole('complementary').locator('.connection')).toHaveText('Reachable');
});

test('Connect tunnel offers file and stored providers, hiding the previous account while another loads or fails', async ({ page, account }) => {
  void account;
  await page.route('**/api/v1/system/dns/providers', route => route.fulfill({ json: { data: {
    pinned: false,
    file: [
      { kind: 'cloudflare', manage_records: false },
      { name: 'alpha', kind: 'cloudflare', manage_records: true },
      { name: 'filed', kind: 'cloudflare', manage_records: true },
    ],
    accounts: ['alpha', 'beta'].map(name => ({ name, kind: 'cloudflare', manage_records: true, created_at_ms: 0, updated_at_ms: 0 })),
  } } }));
  await page.route('**/api/v1/system/tunnel/accounts/alpha', route => route.fulfill({
    json: { data: { accounts: [{ id: 'a'.repeat(32), name: 'Alpha' }] } },
  }));
  let failLookup!: () => void;
  const lookup = new Promise<void>(resolve => { failLookup = resolve; });
  await page.route('**/api/v1/system/tunnel/accounts/beta', async route => {
    await lookup;
    await route.fulfill({ status: 422, json: {
      code: 'tunnel_change_failed', message: 'Beta lookup failed', request_id: 'beta',
    } });
  });

  await page.goto('/dashboard/settings?tab=connections');
  await page.getByRole('button', { name: 'Connect tunnel', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Connect Cloudflare Tunnel' });
  const create = dialog.getByRole('button', { name: 'Create and connect tunnel' });
  await expect(create).toBeEnabled();
  const provider = dialog.getByRole('combobox', { name: 'Cloudflare DNS provider' });
  await expect(provider.getByRole('option')).toHaveText(['alpha', 'filed', 'beta']);
  await provider.selectOption('beta');
  await expect(create).toHaveCount(0);
  failLookup();
  await expect(dialog.getByText('Beta lookup failed')).toBeVisible();
  await expect(create).toHaveCount(0);
});

test('the OAuth client can be removed while the dashboard uses the Tailscale node', async ({ page, account }) => {
  void account;
  await page.goto('/dashboard/settings?tab=connections');
  const saved = await apiRequest(page, 'PUT', 'system/tailnet-services', {
    oauth_client_id: 'k12345CNTRL', oauth_client_secret: 'tskey-client-example', tag: 'tag:piqueld',
  });
  expect(saved.status).toBe(200);
  await rewrite(page, '/api/v1/system/tailscale', data => {
    Object.assign(data.dashboard, {
      enabled: true, source: 'changed', hostname: 'piqueld', state: 'Running', healthy: true,
      dns_name: 'piqueld.tail1234.ts.net.', url: 'https://piqueld.tail1234.ts.net',
      public_url_matches: true, message: 'Running',
    });
  });
  await page.reload();
  const removed: string[] = [];
  page.on('request', request => {
    if (request.method() === 'DELETE') removed.push(new URL(request.url()).pathname);
  });
  const tailscale = card(page, 'Tailscale');
  await tailscale.getByRole('button', { name: 'Edit', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Edit Tailscale' });
  await expect(dialog).toContainText("The dashboard is in use at this node's address.");
  await expect(dialog.getByRole('button', { name: 'Disconnect dashboard node' })).toBeDisabled();
  await expect(dialog.getByRole('button', { name: 'Disconnect everything' })).toBeDisabled();
  await dialog.getByRole('button', { name: 'Remove OAuth client' }).click();
  await confirmDialog(page, 'Remove OAuth client', 'Connected nodes stay connected.');
  await expect(dialog).toBeHidden();
  await expect(tailscale).toContainText('Removed the stored OAuth client.');
  await expect(tailscale.getByRole('link', { name: 'https://piqueld.tail1234.ts.net' })).toBeVisible();
  expect(removed).toEqual(['/api/v1/system/tailnet-services']);
});

test('settings:manage without system:read manages every setting but sees no host', async ({ page, account }) => {
  void account;
  const link = await invite(page, [{ permission: 'settings:manage' }]);
  await register(page, link, 'bob');
  const host: string[] = [];
  page.on('request', request => {
    if (request.url().endsWith('/system/configuration')) host.push(request.url());
  });
  await page.goto('/dashboard/settings?tab=host');
  const tabs = page.getByRole('tablist', { name: 'Settings sections' }).getByRole('tab');
  await expect(tabs).toHaveText(['General', 'Networking', 'Connections', 'Resources', 'Retention']);
  await expect(tabs.first()).toHaveAttribute('aria-selected', 'true');
  const scan = page.getByRole('listitem').filter({ hasText: 'reconciliation.scan_interval_seconds' });
  await scan.getByRole('button', { name: 'Edit Scan interval (seconds)' }).click();
  const seconds = page.getByRole('dialog', { name: 'Edit setting' }).getByRole('textbox');
  await seconds.fill('120');
  await seconds.press('Enter');
  await expect(scan).toContainText('Default: 60');
  await scan.getByRole('button', { name: 'Reset Scan interval (seconds) to its default, 60' }).click();
  await expect(scan).toContainText('Reset, was 120');
  await page.getByRole('tab', { name: 'Networking', exact: true }).click();
  await expect(card(page, 'Ingress')).toBeVisible();
  await expect(card(page, 'Addresses')).toBeVisible();
  await page.getByRole('tab', { name: 'Connections', exact: true }).click();
  await expect(card(page, 'GitHub')).toBeVisible();
  expect(host).toEqual([]);
});

test('registry logins are added, changed keeping their password, and deleted unless configured', async ({ page, account }) => {
  void account;
  await page.goto('/dashboard/settings?tab=connections');
  const logins = card(page, 'Container registries');
  const row = (host: string) => logins.getByRole('row').filter({ hasText: host });

  await expect(row('docker.io')).toContainText('example-hub');
  await expect(row('docker.io')).toContainText('Configuration file');
  await expect(row('docker.io').getByRole('button')).toHaveCount(0);

  await logins.getByRole('button', { name: 'Add login', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Add registry login' });
  await dialog.getByLabel('Registry', { exact: true }).fill('ghcr.io');
  await dialog.getByLabel('Username', { exact: true }).fill('example-bot');
  await dialog.getByLabel('Password or access token', { exact: true }).fill('hunter2-token');
  await dialog.getByRole('button', { name: 'Save login', exact: true }).click();
  await expect(logins).toContainText('Saved the login for ghcr.io.');
  await expect(row('ghcr.io')).toContainText('Stored');

  await row('ghcr.io').getByRole('button', { name: 'Edit', exact: true }).click();
  const edit = page.getByRole('dialog', { name: 'Edit registry login' });
  await expect(edit.getByLabel('Registry', { exact: true })).toBeDisabled();
  await expect(edit.getByLabel('Password or access token', { exact: true })).toHaveValue('');
  await edit.getByLabel('Username', { exact: true }).fill('example-ci');
  await edit.getByRole('button', { name: 'Save login', exact: true }).click();
  await expect(row('ghcr.io')).toContainText('example-ci');
  await expect(page.locator('body')).not.toContainText('hunter2');

  await row('ghcr.io').getByRole('button', { name: 'Delete', exact: true }).click();
  await confirmDialog(page, 'Delete login', 'Delete the login for ghcr.io?');
  await expect(logins).toContainText('Login deleted.');
  await expect(row('ghcr.io')).toHaveCount(0);
});
