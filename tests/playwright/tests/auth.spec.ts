import { readFile, stat } from 'node:fs/promises';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import type { Route } from '@playwright/test';
import {
  test, expect, api, auth, adminToken, apply, call, card, register, proof, resolveEnvironment, webManifest, applicationTab, environmentTab, title, head,
  accountRows, openAccount, done, signUp, confirmPasskey, Passkeys, invite, me, type Account, type Session, type Directory, type Ceremony, type Schemas,
} from '../fixtures.js';

test('setup gates anonymous access, closes permanently, and supports username-less login', async ({ page, daemon, passkeys }) => {
  void passkeys;
  await page.goto('/dashboard/');
  await expect(page.getByRole('heading', { name: 'Set up piqueld' })).toBeVisible();
  expect((await api(page, 'me')).status).toBe(401);
  expect((await page.request.get(`${daemon.origin}/api/v1/applications`)).status()).toBe(401);
  const user = await register(page, daemon.setup, 'alice');
  expect((await auth(page, 'status')).initialized).toBe(true);
  expect((await api(page, 'register/start', {
    invitation: daemon.setup.split('#invite=')[1], user_id: null,
    username: 'intruder', display_name: '', passkey_name: 'Test',
  })).status).toBe(400);
  const cookie = (await page.context().cookies()).find(cookie => cookie.name.startsWith('piqueld_session_'));
  expect(cookie?.httpOnly).toBe(true);
  await page.getByRole('button', { name: 'Sign out', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Sign in with a passkey', exact: true })).toBeVisible();
  expect((await api(page, 'me')).status).toBe(401);
  await page.getByRole('button', { name: 'Sign in with a passkey', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Sign out', exact: true })).toBeVisible();
  // The first account administers the installation.
  expect(await auth<Session>(page, 'me')).toEqual({ user: expect.objectContaining({ id: user.id }), grants: [{ permission: 'admin' }], scoped: false });
});

test('onboarding goes straight to the account at a configured address, survives reload, and closes once the first account exists', async ({ page, daemon, passkeys }) => {
  void passkeys;
  // As if the configuration file set the address the fixture serves.
  await page.route(/\/api\/v1\/setup(\/session)?$/, async route => {
    const response = await route.fetch();
    const json = await response.json();
    json.data.addresses.public_url_source = 'configured';
    await route.fulfill({ response, json });
  });
  await page.goto(daemon.setup);
  await expect(page.getByRole('heading', { name: `Open piqueld at ${daemon.origin}`, exact: true })).toBeVisible();
  const steps = page.getByRole('list', { name: 'Setup steps' });
  await expect(steps.getByRole('listitem').filter({ hasText: 'Dashboard address' })).toContainText('Ready');
  await expect(page.getByRole('button', { name: 'Choose another address', exact: true })).toHaveCount(0);

  const setupCookie = (await page.context().cookies()).find(cookie => cookie.name.startsWith('piqueld_setup_'));
  expect(setupCookie?.httpOnly).toBe(true);
  expect((await page.request.get(`${daemon.origin}/api/v1/applications`)).status()).toBe(401);

  // Reloading keeps the setup session without the #invite= fragment.
  await page.reload();
  await expect(page.getByRole('heading', { name: 'Create your account', exact: true })).toBeVisible();

  await page.getByLabel('Username', { exact: true }).fill('alice');
  await page.getByRole('button', { name: 'Create account with a passkey', exact: true }).click();

  // Once the account exists, onboarding suggests what to do next.
  await expect(page.getByRole('heading', { name: "You're all set", exact: true })).toBeVisible();
  await expect(page.getByText(`piquelctl login --url ${daemon.origin}`, { exact: true })).toBeVisible();
  await expect(page.getByRole('link', { name: 'Connect an agent', exact: true })).toHaveAttribute('href', '/dashboard/agents/new');
  await expect(page.getByRole('link', { name: 'Open applications', exact: true })).toHaveAttribute('href', '/dashboard/applications');
  await expect(page.getByRole('link', { name: 'Open Settings', exact: true })).toHaveAttribute('href', '/dashboard/settings?tab=networking');
  await expect(page.getByRole('link', { name: 'CLI reference', exact: true })).toHaveAttribute('href', 'https://docs.piqueld.dev/user/reference/cli.html');
  await page.getByRole('link', { name: 'Go to the dashboard', exact: true }).click();
  await expect(page).toHaveURL(/\/dashboard\/$/);
  await expect(page.getByRole('button', { name: 'Sign out', exact: true })).toBeVisible();
  expect((await page.request.get(`${daemon.origin}/api/v1/setup`)).status()).toBe(401);
});

test('onboarding asks where to open piqueld, resumes the chosen address after a reload, and keeps public traffic off', async ({ page, daemon }) => {
  await page.goto(daemon.setup);
  await expect(page.getByRole('heading', { name: 'Where will you open piqueld?', exact: true })).toBeVisible();
  const proceed = page.getByRole('button', { name: 'Continue', exact: true });
  await expect(proceed).toBeDisabled();

  await page.getByRole('radio', { name: /Your own domain/ }).check();
  await page.getByLabel('Dashboard hostname', { exact: true }).fill('dashboard.example.com');
  await proceed.click();
  const domain = page.getByRole('heading', { name: 'Open piqueld at https://dashboard.example.com', exact: true });
  await expect(domain).toBeVisible();
  const steps = page.getByRole('list', { name: 'Setup steps' });
  await expect(steps.getByRole('listitem').filter({ hasText: 'DNS zone' })).toContainText('Blocked');
  await expect(page.getByRole('heading', { name: 'Add a DNS provider', exact: true })).toBeVisible();

  const name = page.getByLabel('Name', { exact: true });
  const token = page.getByLabel('API token', { exact: true });
  await name.fill('main');
  await token.fill('synthetic-token');
  await page.route('**/api/v1/setup/dns/providers/main', route => route.fulfill({ status: 422, json: {
    code: 'dns_provider_check_failed', message: 'Provider not saved. The host denied the connection.', request_id: 'check',
  } }));
  await page.getByRole('button', { name: 'Save provider', exact: true }).click();
  await expect(page.getByText('Provider not saved. The host denied the connection.', { exact: true })).toBeVisible();
  await expect(token).toHaveValue('synthetic-token');
  const check = page.getByRole('button', { name: 'Check again', exact: true });
  const refreshed = page.waitForResponse('**/api/v1/setup/dns/refresh');
  await check.click();
  expect((await refreshed).ok()).toBe(true);
  await expect(page.getByText(/No saved provider found/)).toBeVisible();
  await expect(name).toHaveValue('main');
  await expect(token).toHaveValue('synthetic-token');

  await page.reload();
  await expect(domain).toBeVisible();
  await expect(token).toHaveValue('');
  const status = await (await page.request.get(`${daemon.origin}/api/v1/setup`)).json();
  expect(status.data.routes.public.enabled).toBe(false);

  await page.getByRole('button', { name: 'Choose another address', exact: true }).click();
  await page.getByRole('radio', { name: /No domain/ }).check();
  await proceed.click();
  await expect(page.getByRole('heading', { name: `Open piqueld at ${daemon.origin}`, exact: true })).toBeVisible();
  await expect(steps.getByRole('listitem').filter({ hasText: 'Dashboard address' })).toContainText('Ready');
  await expect(page.getByRole('heading', { name: 'Create your account', exact: true })).toBeVisible();
});

test('onboarding edits, deletes and checks again the DNS providers that block the zone step', async ({ page, daemon }) => {
  let conflict = true;
  let accounts = ['main', 'pinned', 'spare'];
  const written: { path: string; body: unknown }[] = [];
  const check = (name: string | null, zone: string) => ({
    ...(name ? { name } : {}), kind: 'cloudflare', manage_records: true, zones: [zone], healthy: !conflict,
    message: conflict ? 'Zones also claimed by another provider are not used: example.com' : 'Ready.',
  });
  const status = async (route: Route) => {
    const response = await route.fetch();
    const { data } = await response.json();
    data.dns_providers = {
      file: [{ kind: 'cloudflare', manage_records: true }, { name: 'pinned', kind: 'ovh', endpoint: 'ovh-ca', manage_records: true }],
      accounts: accounts.map(name => ({ name, kind: 'cloudflare', manage_records: true, created_at_ms: 0, updated_at_ms: 0 })),
    };
    data.dns_checks = [check(null, 'example.com'), check('pinned', 'example.net'), ...accounts.filter(name => name !== 'pinned').map(name => check(name, 'example.com'))];
    await route.fulfill({ response, json: { data } });
  };
  await page.route(/\/api\/v1\/setup(\/session|\/dns\/refresh)?$/, status);
  await page.route('**/api/v1/setup/dns/providers/*', async route => {
    const path = new URL(route.request().url()).pathname;
    if (route.request().method() === 'DELETE') {
      accounts = accounts.filter(name => !path.endsWith(`/${name}`));
      await route.fulfill({ json: { data: true } });
      return;
    }
    written.push({ path, body: route.request().postDataJSON() });
    await route.fulfill({ json: { data: { name: 'main', kind: 'cloudflare', manage_records: true, created_at_ms: 0, updated_at_ms: 1 } } });
  });
  await page.route('**/api/v1/setup/plan', route => route.fulfill({ json: { data: {
    goal: { kind: 'domain', hostname: 'dashboard.example.com' },
    url: daemon.origin,
    restarting: false,
    steps: [
      conflict
        ? { id: 'dns_zone', state: 'blocked', message: 'Several DNS providers claim example.com.', automatic: false,
          next_step: 'Keep one provider for this zone.', action: { kind: 'command', command: 'piquelctl dns provider list' } }
        : { id: 'dns_zone', state: 'ready', message: 'A DNS provider manages the zone.', automatic: false },
      { id: 'private_routes', state: 'pending', message: 'Private routes are off.', automatic: true },
      { id: 'address', state: 'pending', message: `The dashboard is at ${daemon.origin}.`, automatic: true },
      { id: 'access', state: 'pending', message: "Waits for the dashboard's new address.", automatic: false },
      { id: 'account', state: 'pending', message: 'Open the setup link.', automatic: false },
    ],
  } } }));
  await page.goto(daemon.setup);
  await page.getByRole('radio', { name: /Your own domain/ }).check();
  await page.getByLabel('Dashboard hostname', { exact: true }).fill('dashboard.example.com');
  await page.getByRole('button', { name: 'Continue', exact: true }).click();

  const rows = page.getByRole('list', { name: 'DNS providers', exact: true }).getByRole('listitem');
  await expect(rows).toHaveCount(5);
  await expect(rows.first()).toContainText('Read-only');
  await expect(rows.first().getByRole('button')).toHaveCount(0);
  await expect(rows.nth(1)).toContainText('pinned OVH (Canada)example.net');
  await expect(rows.nth(2)).toContainText('Zones also claimed by another provider');
  await expect(rows.nth(3)).toContainText('Unused: set in the configuration file');
  await expect(rows.nth(3)).not.toContainText('Degraded');
  await expect(rows.nth(3).getByRole('button')).toHaveText(['Delete']);

  await page.getByRole('button', { name: 'Edit main', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Edit main', exact: true })).toBeVisible();
  await page.getByLabel('Replace its credentials', { exact: true }).check();
  await page.getByLabel('API token', { exact: true }).fill('synthetic-token');
  await page.getByRole('button', { name: 'Save provider', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Edit main', exact: true })).toHaveCount(0);
  expect(written).toEqual([{ path: '/api/v1/setup/dns/providers/main', body: expect.objectContaining({ credentials: expect.anything() }) }]);

  await page.getByRole('button', { name: 'Delete spare', exact: true }).click();
  await page.getByRole('alertdialog').getByRole('button', { name: 'Delete provider', exact: true }).click();
  await expect(rows).toHaveCount(4);

  conflict = false;
  const refreshed = page.waitForRequest('**/api/v1/setup/dns/refresh');
  await page.getByRole('button', { name: 'Check again', exact: true }).click();
  await refreshed;
  await expect(rows).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Turn on private routes', exact: true })).toBeVisible();
});

test('onboarding names the setting that blocks a step instead of asking for credentials again', async ({ page, daemon }) => {
  let privateRoutes: Schemas['SetupStep'] = {
    id: 'private_routes', state: 'blocked', message: 'The configuration file turns private routes off.', automatic: false,
    next_step: 'Enable private routes in the configuration file and restart piqueld.',
    action: { kind: 'configure', key: 'ingress.private' },
  };
  await page.route('**/api/v1/setup/plan', route => route.fulfill({ json: { data: {
    goal: { kind: 'domain', hostname: 'dashboard.example.com' },
    url: daemon.origin,
    restarting: false,
    steps: [
      {
        id: 'dns_zone', state: 'ready', message: 'A DNS provider manages the zone.', automatic: false,
      },
      privateRoutes,
      { id: 'address', state: 'pending', message: `The dashboard is at ${daemon.origin}.`, automatic: true },
      { id: 'access', state: 'pending', message: "Waits for the dashboard's new address.", automatic: false },
      { id: 'account', state: 'pending', message: 'Open the setup link.', automatic: false },
    ],
  } } }));
  await page.goto(daemon.setup);
  await page.getByRole('radio', { name: /Your own domain/ }).check();
  await page.getByLabel('Dashboard hostname', { exact: true }).fill('dashboard.example.com');
  await page.getByRole('button', { name: 'Continue', exact: true }).click();
  await expect(page.getByText('ingress.private', { exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Check again', exact: true })).toBeVisible();
  await expect(page.getByRole('heading', { name: 'Add a DNS provider', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Turn on private routes', exact: true })).toHaveCount(0);

  privateRoutes = { id: 'private_routes', state: 'blocked', message: 'Caddy cannot read its configuration.', automatic: false };
  await page.getByRole('button', { name: 'Check again', exact: true }).click();
  await expect(page.getByText(privateRoutes.message, { exact: true })).toBeVisible();
  privateRoutes = { id: 'private_routes', state: 'ready', message: 'Private routes are ready.', automatic: false };
  await expect(page.getByRole('button', { name: 'Move the dashboard', exact: true })).toBeVisible();
});

test('onboarding follows a move it did not ask for to the rotated link, once this piqueld answers there', async ({ page, daemon }) => {
  const targetOrigin = 'https://piqueld.tail1234.ts.net';
  let answering: 'nothing' | 'another' | 'this-one' = 'nothing';
  let redirectedTo: string | null = null;
  let plans = 0;
  const goal = { goal: { kind: 'tailscale' } };
  const plan = (moving: boolean) => ({
    ...goal,
    url: daemon.origin,
    restarting: moving,
    steps: [
      { id: 'tailnet_node', state: moving ? 'ready' : 'blocked', message: 'The tailnet node.', automatic: !moving },
      { id: 'address', state: 'pending', message: `The dashboard is at ${daemon.origin}.`, automatic: false },
      { id: 'account', state: 'pending', message: 'Open the setup link.', automatic: false },
    ],
  });
  await page.route(/\/api\/v1\/setup(\/session)?$/, async route => {
    const response = await route.fetch();
    const json = await response.json();
    json.data.tailnet = {
      ...json.data.tailnet,
      enabled: true,
      source: 'changed',
      healthy: true,
      state: 'Running',
      hostname: 'piqueld',
      dns_name: 'piqueld.tail1234.ts.net',
      url: targetOrigin,
      message: 'Connected.',
    };
    await route.fulfill({ response, json });
  });
  await page.route('**/api/v1/setup/plan', async route => {
    expect(route.request().postDataJSON()).toEqual(goal);
    plans += 1;
    await route.fulfill({ json: { data: plan(false) } });
  });
  // The node came up after the page read its plan, so piqueld takes the
  // address step instead of the one the button names.
  await page.route('**/api/v1/setup/advance', async route => {
    expect(route.request().postDataJSON()).toEqual(goal);
    await route.fulfill({ json: { data: {
      applied: 'address',
      address: {
        url: targetOrigin,
        onboarding_url: `${targetOrigin}/dashboard/auth#invite=rotated`,
        setup_id: 'this-one',
      },
      plan: plan(true),
    } } });
  });
  await page.route(`${targetOrigin}/health`, async route => {
    // Neither a proxy's 503 nor another piqueld opens the link.
    const ready = answering !== 'nothing';
    await route.fulfill({
      status: ready ? 200 : 503,
      headers: { 'access-control-allow-origin': '*' },
      contentType: ready ? 'application/json' : 'text/plain',
      body: ready ? JSON.stringify({ status: 'ok', setup_id: answering }) : 'starting',
    });
  });
  await page.route(`${targetOrigin}/dashboard/auth**`, async route => {
    redirectedTo = route.request().url();
    await route.fulfill({ status: 200, contentType: 'text/html', body: '<!doctype html><p>restarted</p>' });
  });

  await page.goto(daemon.setup);
  await expect(page.getByText(`piqueld's tailnet node serves ${targetOrigin}.`)).toBeVisible();
  await page.getByRole('radio', { name: /Your tailnet/ }).check();
  await expect(page.getByLabel('Node name', { exact: true })).toHaveCount(0);
  await page.getByRole('button', { name: 'Continue', exact: true }).click();
  await expect(page.getByRole('heading', { name: `Open piqueld at ${targetOrigin}`, exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Connect again', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Restarting…', exact: true })).toBeVisible();
  expect(plans).toBe(1);
  // The address the page offers to open meanwhile carries no setup secret.
  const open = page.getByRole('link', { name: 'Open the address in a new tab', exact: true });
  await expect(open).toHaveAttribute('href', targetOrigin, { timeout: 20_000 });
  expect(await page.content()).not.toContain('rotated');
  answering = 'another';
  await expect(page.getByText("but it isn't this one restarted")).toBeVisible();
  await expect(open).toHaveCount(0);
  expect(redirectedTo).toBeNull();
  answering = 'this-one';
  await expect(page).toHaveURL(`${targetOrigin}/dashboard/auth?moved#invite=rotated`);
});

test('rejects assertion replay, substituted user handles, and downgraded user verification', async ({ page, account, passkeys }) => {
  void account;
  const signed = await proof(page, await auth<Ceremony>(page, 'login/start', {}));
  expect((await api(page, 'login/finish', signed)).status).toBe(200);
  // A replayed assertion finds its challenge already used.
  expect((await api(page, 'login/finish', signed)).status).toBe(400);
  const wrong = await proof(page, await auth<Ceremony>(page, 'login/start', {}));
  wrong.credential.response.userHandle = Buffer.from('not-an-account').toString('base64url');
  expect((await api(page, 'login/finish', wrong)).status).toBe(401);
  const challenge = await auth<Ceremony>(page, 'login/start', {});
  challenge.options.publicKey.userVerification = 'discouraged';
  await passkeys.verified(false);
  const downgraded = await proof(page, challenge);
  await passkeys.verified(true);
  expect((await api(page, 'login/finish', downgraded)).status).toBe(401);
});

test('invitations carry grants and limit what the new account may see and change', async ({ page, account }) => {
  await page.goto('/dashboard/accounts');
  await page.getByRole('button', { name: 'Invite', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Create invitation' });
  await dialog.getByLabel('Preset').selectOption('developer');
  await dialog.getByRole('button', { name: 'Create link', exact: true }).click();
  const secret = page.locator('.secret-box');
  await expect(secret).toContainText('#invite=');
  const link = (await secret.innerText()).trim();
  // Only the notice about the link is announced, and Done removes the link.
  await expect(page.locator('[role=status]', { hasText: link })).toHaveCount(0);
  await page.getByRole('button', { name: 'Done', exact: true }).click();
  await expect(secret).toHaveCount(0);
  const bob = await register(page, link, 'bob');
  expect((await api(page, 'register/start', {
    invitation: link.split('#invite=')[1], user_id: null,
    username: 'late', display_name: '', passkey_name: 'Test',
  })).status).toBe(400);
  const permissions = (await auth<Session>(page, 'me')).grants.map(grant => grant.permission);
  expect(permissions).toContain('apps:deploy');
  expect(permissions).not.toContain('accounts:manage');
  // Without accounts:manage, Bob sees and changes only his own account.
  await page.goto('/dashboard/accounts');
  await expect(accountRows(page)).toHaveCount(1);
  await expect(accountRows(page).getByRole('link', { name: 'bob', exact: true })).toBeVisible();
  const denied = await api<Schemas['ErrorBody']>(page, 'manage', {
    action: 'update_user', user_id: account.id, username: 'taken-over', display_name: '',
  });
  expect(denied.status).toBe(403);
  expect(denied.body.code).toBe('permission_denied');
  expect((await auth<Directory>(page, 'directory')).users.map(entry => entry.user.id)).toEqual([bob.id]);
});

test('an application shows only the controls the account may use on it', async ({ page, account }) => {
  void account;
  const { app, env, generation } = await apply(page, webManifest('limited'));
  const link = await invite(page, [
    { permission: 'apps:read', applications: [app] },
    { permission: 'secrets:write', applications: [app] },
  ]);
  await register(page, link, 'bob');

  // Bob may read the application, but not rename, deploy, or delete it.
  await page.goto(`/dashboard/applications/${app}`);
  await expect(title(page)).toHaveText('limited');
  await expect(head(page).getByRole('button')).toHaveCount(0);
  await expect(applicationTab(page, 'Events')).toHaveCount(0);
  await applicationTab(page, 'Settings').click();
  await expect(page.getByRole('heading', { name: 'Delete application', exact: true })).toHaveCount(0);
  await applicationTab(page, 'Overview').click();
  await expect(page.getByRole('list', { name: 'Environments' }).getByRole('link')).toHaveText(['production']);
  await expect(page.getByRole('list', { name: 'Environments' }).getByRole('button')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'New environment', exact: true })).toHaveCount(0);

  // Its configuration is read-only, while secrets:write still stores secrets.
  await applicationTab(page, 'Configuration').click();
  await expect(page.getByText('Read-only: editing this configuration requires the apps:write permission.')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Add secret file', exact: true })).toBeDisabled();
  const store = card(page, 'Secret store');
  await store.getByLabel('Secret name', { exact: true }).fill('token');
  await store.getByLabel('Value', { exact: true }).fill('hunter2');
  await store.getByRole('button', { name: 'Save secret', exact: true }).click();
  await expect(store.getByText('Secret saved. Deploy to use its new version.')).toBeVisible();

  // A link to a hidden tab opens the environment's overview instead, and
  // the deployed environment offers no Stop.
  await resolveEnvironment(page, env, generation);
  await page.goto(`/dashboard/applications/${app}/environments/${env}?tab=logs`);
  await expect(environmentTab(page, 'Overview')).toHaveAttribute('aria-selected', 'true');
  await expect(environmentTab(page, 'Logs')).toHaveCount(0);
  await expect(environmentTab(page, 'Events')).toHaveCount(0);
  await expect(head(page).getByRole('button')).toHaveCount(0);
  await environmentTab(page, 'Settings').click();
  await expect(page.getByRole('heading', { name: 'Delete environment', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Rename environment', exact: true })).toBeDisabled();
});

test('a confirmation pending when the session ends is cancelled, never retried as someone else', async ({ page, account, passkeys }) => {
  void account;
  await confirmPasskey(page);
  const link = await invite(page, []);
  // Each account signs in with its own passkey: the authenticator holds only
  // the one whose turn it is.
  const alices = await passkeys.credentials();
  await passkeys.reset();
  await register(page, link, 'bob');
  const bobs = await passkeys.credentials();
  await api(page, 'logout', {});
  await passkeys.reset();
  await passkeys.restore(alices);
  await page.goto('/dashboard/');
  await page.getByRole('button', { name: 'Sign in with a passkey', exact: true }).click();
  await expect(page.getByRole('navigation', { name: 'Dashboard navigation' })).toBeVisible();

  // Alice's invitation is refused for want of a recent sign-in.
  let invitations = 0;
  await page.route('**/api/v1/auth/manage', async route => {
    if (route.request().postDataJSON().action !== 'create_invitation') return route.continue();
    if (++invitations > 1) return route.continue();
    await route.fulfill({ status: 403, json: {
      code: 'reauthentication_required', message: 'Confirm with your passkey', details: { step_up: true },
    } });
  });
  await page.goto('/dashboard/accounts');
  await page.getByRole('button', { name: 'Invite', exact: true }).click();
  await page.getByRole('dialog', { name: 'Create invitation' }).getByRole('button', { name: 'Create link', exact: true }).click();
  const confirming = page.getByRole('dialog', { name: 'Confirm with your passkey' });
  await expect(confirming).toBeVisible();
  // Her session ends while she is asked, and bob signs in instead.
  await api(page, 'logout', {});
  await confirming.getByRole('button', { name: 'Confirm with passkey', exact: true }).click();
  const expired = page.getByRole('dialog', { name: 'Your session has expired' });
  await expect(expired).toBeVisible();
  await passkeys.reset();
  await passkeys.restore(bobs);
  await expired.getByRole('button', { name: 'Sign in with a passkey', exact: true }).click();
  await expect(expired).toHaveCount(0);
  await expect(page.getByRole('main')).toBeVisible();
  // Alice's confirmation went with her session, so nothing asks bob to
  // confirm it, and her invitation is never sent again.
  await expect(confirming).toHaveCount(0);
  expect(invitations).toBe(1);
});

test('adding a passkey asks to confirm with an existing one, then continues once', async ({ page, daemon, passkeys }) => {
  // Unlike the `account` fixture's, the setup link's session isn't confirmed.
  await register(page, daemon.setup, 'alice');
  const alice = await openAccount(page, 'alice', 'Access');
  await alice.getByRole('button', { name: 'Add passkey', exact: true }).click();
  const adding = page.getByRole('dialog', { name: 'Add passkey' });
  await adding.getByLabel('Passkey name', { exact: true }).fill('Phone');
  const confirming = page.getByRole('dialog', { name: 'Confirm with your passkey' });
  await adding.getByRole('button', { name: 'Add passkey', exact: true }).click();
  await confirming.getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect(adding.getByText(/^Cancelled/)).toBeVisible();
  await expect(adding.getByLabel('Passkey name', { exact: true })).toHaveValue('Phone');
  // Confirming retries the refused request: this authenticator already holds
  // alice's passkey, so only the registration it starts then fails.
  await adding.getByRole('button', { name: 'Add passkey', exact: true }).click();
  await confirming.getByRole('button', { name: 'Confirm with passkey', exact: true }).click();
  await expect(confirming).toHaveCount(0);
  await expect(adding.getByText(/^Cancelled/)).toHaveCount(0);
  await expect(adding.locator('.notice')).toBeVisible();
  // The session is fresh now, so another authenticator adds without asking.
  await passkeys.reset();
  await adding.getByRole('button', { name: 'Add passkey', exact: true }).click();
  await expect(page.getByText('Passkey added.', { exact: true })).toBeVisible();
  await expect(confirming).toHaveCount(0);
});

test('a passkey registration whose confirmation lapsed confirms again and starts over', async ({ page, account, passkeys }) => {
  void account;
  await confirmPasskey(page);
  // The authenticator holds alice's passkey only while she confirms with it:
  // registering refuses an authenticator that holds one already.
  const alices = await passkeys.credentials();
  await passkeys.reset();
  let starts = 0;
  await page.route('**/api/v1/auth/register/start', async route => {
    if (++starts === 2) await passkeys.reset();
    await route.continue();
  });
  // The first finish is refused as if the 2 minutes ran out meanwhile.
  const finishes: string[] = [];
  await page.route('**/api/v1/auth/register/finish', async route => {
    finishes.push(route.request().postDataJSON().id);
    if (finishes.length > 1) return route.continue();
    await route.fulfill({ status: 403, json: {
      code: 'reauthentication_required', message: 'Confirm with your passkey', details: { step_up: true },
    } });
  });
  const alice = await openAccount(page, 'alice', 'Access');
  await alice.getByRole('button', { name: 'Add passkey', exact: true }).click();
  const adding = page.getByRole('dialog', { name: 'Add passkey' });
  await adding.getByLabel('Passkey name', { exact: true }).fill('Phone');
  await adding.getByRole('button', { name: 'Add passkey', exact: true }).click();
  const confirming = page.getByRole('dialog', { name: 'Confirm with your passkey' });
  await expect(confirming).toBeVisible();
  // Without the passkey the refused ceremony created, which is alice's too.
  await passkeys.reset();
  await passkeys.restore(alices);
  await confirming.getByRole('button', { name: 'Confirm with passkey', exact: true }).click();
  await expect(page.getByText('Passkey added.', { exact: true })).toBeVisible();
  // A new ceremony, never the consumed one again.
  expect(starts).toBe(2);
  expect(finishes).toHaveLength(2);
  expect(finishes[1]).not.toBe(finishes[0]);
  const keys = alice.getByRole('list', { name: 'Passkeys' }).getByRole('listitem');
  await expect(keys).toHaveCount(2);
});

test('copy buttons are hidden without a clipboard API, as on plain HTTP origins', async ({ page, account }) => {
  void account;
  await page.addInitScript(() => Object.defineProperty(Navigator.prototype, 'clipboard', { get: () => undefined }));
  await page.goto('/dashboard/accounts');
  await page.getByRole('button', { name: 'Invite', exact: true }).click();
  await page.getByRole('dialog', { name: 'Create invitation' }).getByRole('button', { name: 'Create link', exact: true }).click();
  await expect(page.locator('.secret-box')).toContainText('#invite=');
  await expect(page.getByRole('button', { name: 'Copy to clipboard', exact: true })).toHaveCount(0);
});

test('enrollment links add a passkey only to their account', async ({ page, account, browser }) => {
  void account;
  const invitation = await invite(page, []);
  const context = await browser.newContext();
  try {
    const recipient = await context.newPage();
    const device = await Passkeys.create(recipient);
    try {
      const bob = await register(recipient, invitation, 'bob');
      // An administrator cannot register a passkey for Bob directly.
      expect((await api(page, 'register/start', {
        invitation: null, user_id: bob.id, username: '', display_name: '', passkey_name: 'Takeover',
      })).status).toBe(400);
      const card = await openAccount(page, 'bob', 'Access');
      await card.getByRole('button', { name: 'Create enrollment link', exact: true }).click();
      const secret = page.locator('.secret-box');
      await expect(secret).toContainText('#enroll=');
      const link = (await secret.innerText()).trim();
      // Bob signs out and enrolls a fresh authenticator through the link.
      await recipient.getByRole('button', { name: 'Sign out', exact: true }).click();
      await expect(recipient.getByRole('button', { name: 'Sign in with a passkey', exact: true })).toBeVisible();
      await device.reset();
      await recipient.goto(link);
      await expect(recipient.getByRole('heading', { name: 'Add a passkey', exact: true })).toBeVisible();
      await recipient.getByRole('button', { name: 'Register passkey', exact: true }).click();
      await expect(recipient).toHaveURL(/\/dashboard\/$/);
      expect((await me(recipient)).id).toBe(bob.id);
      expect((await api(recipient, 'register/start', {
        invitation: link.split('#enroll=')[1], user_id: null, username: '', display_name: '', passkey_name: 'Again',
      })).status).toBe(400);
    } finally { await device.close(); }
  } finally { await context.close(); }
});

test('a transferable invitation can be redeemed successfully only once under a race', async ({ page, account, browser, daemon }) => {
  void account;
  const link = await invite(page, []);
  const contexts = await Promise.all([browser.newContext(), browser.newContext()]);
  try {
    const recipients = await Promise.all(contexts.map(context => context.newPage()));
    const devices = await Promise.all(recipients.map(page => Passkeys.create(page)));
    try {
      const proofs = await Promise.all(recipients.map(async (recipient, index) => {
        await recipient.goto(`${daemon.origin}/dashboard/auth`);
        const challenge = await auth<Ceremony>(recipient, 'register/start', {
          invitation: link.split('#invite=')[1], user_id: null,
          username: `racer${index}`, display_name: '', passkey_name: 'Race',
        });
        return proof(recipient, challenge, true);
      }));
      const results = await Promise.all(recipients.map((recipient, index) => api(recipient, 'register/finish', proofs[index])));
      expect(results.map(result => result.status).sort()).toEqual([200, 400]);
    } finally { await Promise.all(devices.map(device => device.close())); }
  } finally { await Promise.all(contexts.map(context => context.close())); }
});

test('CLI device approval, private credentials, API tokens, revocation and expired logout', async ({ page, account, cli }) => {
  const login = cli.start(['login']);
  try {
    // The printed link carries the code, so opening it goes straight to the review.
    const link = await login.waitForOutput(/Open (\S+)/, 'stderr');
    const code = await login.waitForOutput(/Check the page shows code: ([A-Z2-9-]+)/, 'stderr');
    expect(link).toMatch(new RegExp(`/dashboard/auth#device=${code}$`));
    await page.goto(link);
    await expect(page.locator('.device-request')).toContainText(code);
    await expect(page.locator('.device-request')).toContainText("the daemon's local Unix socket");
    await page.getByRole('button', { name: 'Approve CLI login', exact: true }).click();
    await expect(page.getByText('CLI approved. You can return to your terminal.', { exact: true })).toBeVisible();
    await expect.poll(() => login.child.exitCode).toBe(0);
    const who = await cli.run(['--json', 'whoami']);
    expect(who.code, who.stderr).toBe(0);
    expect(JSON.parse(who.stdout).user.id).toBe(account.id);
    expect((await stat(cli.env.PIQUELD_CREDENTIALS_FILE!)).mode & 0o777).toBe(0o600);
    expect((await cli.run(['logout'])).code).toBe(0);
    expect((await cli.run(['whoami'])).code).not.toBe(0);
    const token = await adminToken(page, 'Test');
    expect(token).toMatch(/^pqd_/);
    expect((await cli.run(['whoami'], token)).code).toBe(0);
    // The dashboard's background refresh runs only when the test advances
    // the clock, once the session is revoked.
    await page.clock.install();
    await page.goto('/dashboard/accounts');
    // Revoke only once the reloaded dashboard has signed in again: revoked
    // before that, it never had a session to expire and shows the sign-in page.
    await expect(accountRows(page).getByRole('link', { name: 'alice', exact: true })).toBeVisible();
    await auth(page, 'manage', { action: 'revoke_all', user_id: account.id });
    expect((await cli.run(['whoami'], token)).code).not.toBe(0);
    await page.clock.runFor(16_000);
    const dialog = page.getByRole('dialog');
    await expect(dialog).toBeVisible();
    await dialog.getByRole('button', { name: 'Sign out', exact: true }).click();
    await expect(page.getByRole('button', { name: 'Sign in with a passkey', exact: true })).toBeVisible();
    await expect(dialog).toHaveCount(0);
  } finally { await login.stop(); }
});

test('a CLI login confirms itself with a passkey on the device page, without signing in again', async ({ page, account, cli }) => {
  const login = cli.start(['login']);
  try {
    await page.goto(await login.waitForOutput(/Open (\S+)/, 'stderr'));
    await page.getByRole('button', { name: 'Approve CLI login', exact: true }).click();
    await expect.poll(() => login.child.exitCode).toBe(0);
  } finally { await login.stop(); }
  const saved = JSON.parse(await readFile(cli.env.PIQUELD_CREDENTIALS_FILE!, 'utf8'));
  const [endpoint] = Object.values(saved.endpoints) as { accounts: Record<string, { token: string }> }[];
  const bearer = { Authorization: `Bearer ${endpoint.accounts[account.id].token}` };
  // What piquelctl asks when a sensitive action is refused for want of a
  // recent passkey sign-in.
  const started = await page.request.post('/api/v1/auth/device/confirm', { headers: bearer, data: { action: 'create_token' } });
  expect(started.status()).toBe(200);
  const start = await started.json();
  // A full load: the page reads its code from the fragment once.
  await page.goto('/dashboard/');
  await page.goto(start.verification_uri_complete);
  const request = page.locator('.device-request');
  await expect(request).toContainText('Login to confirm');
  await expect(request).toContainText('create an API token');
  await page.getByRole('button', { name: 'Confirm CLI login', exact: true }).click();
  await expect(page.getByText('CLI login confirmed. piquelctl continues by itself.', { exact: true })).toBeVisible();
  const polled = await page.request.post('/api/v1/auth/device/poll', { headers: bearer, data: { device_code: start.device_code } });
  expect(await polled.json()).toMatchObject({ status: 'complete', token: null, user: { id: account.id } });
  // It confirmed the saved login rather than issuing another.
  const { credentials } = await auth<Directory>(page, 'directory');
  const logins = credentials.filter(credential => credential.kind === 'cli');
  expect(logins).toHaveLength(1);
});

test('the CLI edits and deletes accounts and manages their passkeys, links and credentials', async ({ page, account, browser, cli }) => {
  // Tokens can't create invitations, so the browser does.
  const token = await adminToken(page, 'cli');
  const ctl = async (...args: string[]) => {
    const result = await cli.run(['--json', ...args], token);
    expect(result.code, result.stderr).toBe(0);
    return result.stdout ? JSON.parse(result.stdout) : null;
  };
  const context = await browser.newContext();
  try {
    const recipient = await context.newPage();
    const device = await Passkeys.create(recipient);
    try {
      const bob = await register(recipient, await invite(page, []), 'bob');
      const updated = await ctl('account', 'update', 'bob', '--username', 'robert', '--display-name', 'Robert');
      expect(updated.accounts[0].user).toMatchObject({ id: bob.id, username: 'robert', display_name: 'Robert' });

      const [passkey] = await ctl('account', 'passkey', 'list', 'robert');
      expect(passkey.user_id).toBe(bob.id);
      await ctl('account', 'passkey', 'rename', passkey.id, 'Laptop');
      expect((await ctl('account', 'passkey', 'list', 'robert'))[0].name).toBe('Laptop');

      // Bob's browser session ends with the rest of his credentials.
      expect(await ctl('token', 'list', '--user', 'robert')).not.toHaveLength(0);
      await ctl('token', 'revoke', '--all', '--user', 'robert', '--yes');
      expect(await ctl('token', 'list', '--user', 'robert')).toHaveLength(0);
      expect((await api(recipient, 'me')).status).toBe(401);

      await invite(page, []);
      const [pending] = await ctl('account', 'invitation', 'list');
      await ctl('account', 'invitation', 'revoke', pending.id);
      expect(await ctl('account', 'invitation', 'list')).toHaveLength(0);

      await ctl('account', 'passkey', 'remove', passkey.id, '--yes');
      expect(await ctl('account', 'passkey', 'list', 'robert')).toHaveLength(0);
      await ctl('account', 'delete', 'robert', '--yes');
      expect((await ctl('account', 'list')).accounts.map((entry: Account) => entry.user.id)).toEqual([account.id]);
    } finally { await device.close(); }
  } finally { await context.close(); }
});

test('account deletion can be cancelled, cascades by default, and the last administrator is protected', async ({ page, account }) => {
  const link = await invite(page, [{ permission: 'admin' }]);
  const bob = await register(page, link, 'bob');
  const alice = await openAccount(page, 'alice');
  const deleting = page.getByRole('dialog', { name: 'Delete account' });
  await alice.getByRole('button', { name: 'Delete account', exact: true }).click();
  await deleting.getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect(deleting).toBeHidden();
  expect((await auth<Directory>(page, 'directory')).users.map(entry => entry.user.id)).toContain(account.id);
  // Bob's passkey came from alice's invitation, so deleting alice with what
  // she issued would leave no administrator able to sign in.
  await alice.getByRole('button', { name: 'Delete account', exact: true }).click();
  await deleting.getByRole('button', { name: 'Delete account', exact: true }).click();
  await expect(page.getByRole('alert')).toContainText('at least one account must keep admin on every application and a passkey');
  expect((await auth<Directory>(page, 'directory')).users.map(entry => entry.user.id)).toContain(account.id);
  await alice.getByRole('button', { name: 'Delete account', exact: true }).click();
  await deleting.getByRole('checkbox', { name: 'Also revoke what it issued' }).uncheck();
  await deleting.getByRole('button', { name: 'Delete account', exact: true }).click();
  // Deleting returns to the directory, which no longer lists the account.
  await expect(page).toHaveURL(/\/dashboard\/accounts$/);
  await expect(accountRows(page).getByRole('link', { name: 'alice', exact: true })).toHaveCount(0);
  expect((await auth<Directory>(page, 'directory')).users.map(entry => entry.user.id)).not.toContain(account.id);
  expect((await api(page, 'manage', { action: 'delete_user', user_id: bob.id })).status).toBe(409);
});

test('a mobile sign-in is named on the device page and returns to the app, which still polls the daemon', async ({ page, account }) => {
  // What the mobile app sends: it starts at the daemon, then opens the link.
  await page.goto('/dashboard/');
  const start = await auth<Schemas['DeviceStart']>(page, 'device/start', { client: 'mobile' });
  expect(start.client).toBe('mobile');
  await page.goto(start.verification_uri_complete!);
  const request = page.locator('.device-request');
  await expect(request).toContainText('piqueld mobile app');
  // The app shows no code to compare.
  await expect(request).not.toContainText(start.user_code);
  await expect(page.getByRole('heading', { name: 'Sign in to the mobile app', exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Approve mobile app', exact: true }).click();
  await expect(page.getByText('Mobile app approved. Returning you to the app.', { exact: true })).toBeVisible();
  // The return address is fixed and carries nothing: the app polls for its session.
  await expect(page.getByRole('link', { name: 'Return to the app', exact: true })).toHaveAttribute('href', 'piqueld-mobile://auth/return');
  expect(await auth(page, 'device/poll', { device_code: start.device_code })).toMatchObject({ status: 'complete', user: { id: account.id } });
  const { credentials } = await auth<Directory>(page, 'directory');
  expect(credentials.filter(credential => credential.name === 'piqueld-mobile').map(credential => credential.kind)).toEqual(['cli']);
});

test('a CLI login denied on the device page stops waiting', async ({ page, account, cli }) => {
  void account;
  const login = cli.start(['login']);
  try {
    await page.goto(await login.waitForOutput(/Open (\S+)/, 'stderr'));
    await page.getByRole('button', { name: 'Deny', exact: true }).click();
    await expect(page.getByText('CLI login denied. piquelctl stops waiting.', { exact: true })).toBeVisible();
    await expect.poll(() => login.child.exitCode).toBeGreaterThan(0);
    expect(login.stderr).toContain('login denied in the browser');
  } finally { await login.stop(); }
});

test('CLI approval survives signing in first, and a typed code is reviewed before approval', async ({ page, account, cli }) => {
  void account;
  const login = cli.start(['login']);
  try {
    const link = await login.waitForOutput(/Open (\S+)/, 'stderr');
    const code = await login.waitForOutput(/Check the page shows code: ([A-Z2-9-]+)/, 'stderr');
    // Signed out, the link asks for a passkey and keeps its code for after.
    await page.context().clearCookies();
    await page.goto(link);
    await page.getByRole('button', { name: 'Sign in with a passkey', exact: true }).click();
    const request = page.locator('.device-request');
    await expect(request).toContainText(code);
    // Entering another code returns to the code entry, which refuses an unknown code.
    await page.getByRole('button', { name: 'Enter another code', exact: true }).click();
    const input = page.getByLabel('Code', { exact: true });
    await expect(input).toHaveValue(code);
    const review = page.getByRole('button', { name: 'Review request', exact: true });
    await input.fill('ZZZZ-ZZZZ');
    await review.click();
    await expect(page.getByRole('alert')).toContainText('device code is invalid or expired');
    await expect(request).toHaveCount(0);
    await input.fill(code);
    await review.click();
    await page.getByRole('button', { name: 'Approve CLI login', exact: true }).click();
    await expect(page.getByText('CLI approved. You can return to your terminal.', { exact: true })).toBeVisible();
    await expect.poll(() => login.child.exitCode).toBe(0);
  } finally { await login.stop(); }
});

test('revoking a CLI login on the dashboard revokes the tokens it created, unless unchecked', async ({ page, account, cli }) => {
  void account;
  /** Logs piquelctl in, approved by the page's session, and creates a token with it. */
  const loginWithToken = async () => {
    const login = cli.start(['login']);
    try {
      await page.goto(await login.waitForOutput(/Open (\S+)/, 'stderr'));
      await page.getByRole('button', { name: 'Approve CLI login', exact: true }).click();
      await expect.poll(() => login.child.exitCode).toBe(0);
    } finally { await login.stop(); }
    const created = await cli.run(['token', 'create', 'ci', '--preset', 'read-only']);
    expect(created.code, created.stderr).toBe(0);
    return created.stdout.trim();
  };
  /** Opens the confirmation for revoking the piquelctl login. */
  const revoke = async () => {
    const access = await openAccount(page, 'alice', 'Access');
    const login = access.getByRole('row').filter({ has: page.getByRole('cell', { name: 'piquelctl', exact: true }) });
    await login.getByRole('button', { name: 'Revoke', exact: true }).click();
    const dialog = page.getByRole('dialog', { name: 'Revoke credential' });
    await expect(dialog.getByRole('checkbox', { name: 'Also revoke what it issued' })).toBeChecked();
    return dialog;
  };

  const issued = await loginWithToken();
  let dialog = await revoke();
  await dialog.getByRole('button', { name: 'Revoke', exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect.poll(async () => (await cli.run(['whoami'], issued)).code).not.toBe(0);

  const kept = await loginWithToken();
  dialog = await revoke();
  await dialog.getByRole('checkbox', { name: 'Also revoke what it issued' }).uncheck();
  await dialog.getByRole('button', { name: 'Revoke', exact: true }).click();
  await expect.poll(async () => (await cli.run(['whoami'])).code).not.toBe(0);
  expect((await cli.run(['whoami'], kept)).code).toBe(0);
});

test.describe('as the host operator', () => {
  test.use({ processEnv: { PIQUELD_PLAYWRIGHT_HOST_OPERATOR: '1' } });

  test('signs in with a one-time link, cannot approve CLI logins, and is revoked by an administrator', async ({ page, account, browser, cli, daemon }) => {
    void account;
    const issued = await cli.run(['--json', 'sign-in-link']);
    expect(issued.code, issued.stderr).toBe(0);
    const context = await browser.newContext();
    try {
      const operator = await context.newPage();
      await operator.goto(JSON.parse(issued.stdout).url);
      await expect(operator.getByRole('heading', { name: 'Sign in as the host operator', exact: true })).toBeVisible();
      // The secret leaves the address bar as soon as the page reads it.
      await expect(operator).toHaveURL(`${daemon.origin}/dashboard/auth`);
      await operator.getByRole('button', { name: 'Sign in as host operator', exact: true }).click();
      await expect(operator).toHaveURL(`${daemon.origin}/dashboard/`);
      await operator.goto(`${daemon.origin}/dashboard/auth#device`);
      await expect(operator.getByText(/^The host operator cannot approve device sign-ins/)).toBeVisible();
      await expect(operator.getByLabel('Code', { exact: true })).toHaveCount(0);

      // Not being an account, it manages accounts but issues no links or tokens.
      await operator.goto(`${daemon.origin}/dashboard/accounts`);
      await expect(operator.getByRole('button', { name: 'Invite', exact: true })).toHaveCount(0);
      const alice = await openAccount(operator, 'alice', 'Access');
      await expect(alice.getByText(/An account with accounts:manage can send them a single-use enrollment link/)).toBeVisible();
      await expect(alice.getByRole('button', { name: 'Create enrollment link', exact: true })).toHaveCount(0);
      await expect(alice.getByRole('button', { name: 'New token', exact: true })).toHaveCount(0);

      await page.goto('/dashboard/accounts');
      const sessions = page.locator('section').filter({ has: page.getByRole('heading', { name: 'Host operator sessions', exact: true }) });
      await sessions.getByRole('button', { name: 'Revoke', exact: true }).click();
      await expect(sessions).toHaveCount(0);
      expect((await api(operator, 'me')).status).toBe(401);
    } finally { await context.close(); }
  });
});

test('the dashboard creates an API token within its form and its account\'s limits, and revokes it', async ({ page, account, cli }) => {
  void account;
  const { app: blog } = await apply(page, webManifest('blog'));
  const link = await invite(page, [
    { permission: 'apps:read', applications: [blog] }, { permission: 'apps:deploy', applications: [blog] },
  ]);
  await register(page, link, 'bob');
  const bob = await openAccount(page, 'bob', 'Access');
  await bob.getByRole('button', { name: 'New token', exact: true }).click();
  const form = page.getByRole('dialog', { name: 'New API token' });
  const effective = form.locator('.field', { hasText: 'Effective access' }).locator('.grant-list li');
  // New tokens start read-only, and every choice stays within Bob's access.
  await expect(effective).toHaveText(['apps:read on blog']);
  await form.getByLabel('Preset').selectOption('developer');
  await expect(effective).toHaveText(['apps:read on blog', 'apps:deploy on blog']);

  // An invalid field is reported in the form, which stays open.
  const days = form.getByLabel('Expires in days (blank: never)', { exact: true });
  const create = form.getByRole('button', { name: 'Create token', exact: true });
  await form.getByLabel('New token name', { exact: true }).fill('ci');
  await days.fill('0');
  await create.click();
  await expect(form.getByRole('alert')).toHaveText('Enter a positive number of days, or leave blank');
  await days.fill('30');
  await create.click();
  // Bob signed up through his invitation, which is no passkey sign-in, so
  // creating a token first asks him to confirm; then it goes through.
  const confirming = page.getByRole('dialog', { name: 'Confirm with your passkey' });
  await confirming.getByRole('button', { name: 'Confirm with passkey', exact: true }).click();
  await expect(form).toBeHidden();
  await expect(confirming).toHaveCount(0);
  const token = await done(page);

  const row = bob.getByRole('row').filter({ has: page.getByRole('cell', { name: 'ci', exact: true }) });
  await expect(row.locator('.grant-list li')).toHaveText(['apps:read on blog', 'apps:deploy on blog']);
  await expect(row).not.toContainText('Never');
  const who = await cli.run(['--json', 'whoami'], token);
  expect(who.code, who.stderr).toBe(0);
  expect(JSON.parse(who.stdout)).toMatchObject({ scoped: true, grants: [
    { permission: 'apps:read', applications: [blog] }, { permission: 'apps:deploy', applications: [blog] },
  ] });
  await row.getByRole('button', { name: 'Revoke', exact: true }).click();
  await page.getByRole('dialog', { name: 'Revoke credential' }).getByRole('button', { name: 'Revoke', exact: true }).click();
  await expect(row).toHaveCount(0);
  expect((await cli.run(['whoami'], token)).code).not.toBe(0);
});

test('editing grants that mix scopes warns, then applies the chosen applications to every permission', async ({ page, account, browser }) => {
  void account;
  const { app: blog } = await apply(page, webManifest('blog'));
  const { app: shop } = await apply(page, webManifest('shop'));
  const link = await invite(page, [
    { permission: 'apps:read' }, { permission: 'apps:deploy', applications: [blog] },
  ]);
  await signUp(browser, link, 'bob');
  const bob = await openAccount(page, 'bob');
  const original = ['apps:read on every application', 'apps:deploy on blog'];
  await expect(bob.locator('.grant-list li')).toHaveText(original);
  const edit = bob.getByRole('button', { name: 'Edit grants', exact: true });
  const save = bob.getByRole('button', { name: 'Save grants', exact: true });
  // Saving without changing the selection keeps grants it cannot show.
  await edit.click();
  await save.click();
  await expect(save).toHaveCount(0);
  await expect(bob.locator('.grant-list li')).toHaveText(original);
  await edit.click();
  await expect(bob.getByText(/^These grants cover different applications per permission/)).toBeVisible();
  await expect(bob.getByLabel('Application permissions apply to every application, including future ones')).not.toBeChecked();
  await expect(bob.getByLabel('blog', { exact: true })).toBeChecked();
  await bob.getByLabel('blog', { exact: true }).setChecked(false);
  await expect(bob.getByText('Select at least one application, or application permissions grant nothing.', { exact: true })).toBeVisible();
  await bob.getByLabel('shop', { exact: true }).setChecked(true);
  await save.click();
  await expect(bob.locator('.grant-list li')).toHaveText(['apps:read on shop', 'apps:deploy on shop']);
  const saved = (await auth<Directory>(page, 'directory')).users.find(entry => entry.user.username === 'bob')!.grants;
  expect(saved).toEqual([
    { permission: 'apps:read', applications: [shop] },
    { permission: 'apps:deploy', applications: [shop] },
  ]);
});

test('saving an account\'s profile keeps its grants edit open', async ({ page, account, browser }) => {
  void account;
  const link = await invite(page, [{ permission: 'apps:read' }]);
  await signUp(browser, link, 'bob');
  const bob = await openAccount(page, 'bob');
  await bob.getByRole('button', { name: 'Edit grants', exact: true }).click();
  const saveGrants = bob.getByRole('button', { name: 'Save grants', exact: true });
  await expect(saveGrants).toBeVisible();
  // Saving refetches the directory, which only the Profile card shows anew.
  const refetched = page.waitForResponse(response => new URL(response.url()).pathname === '/api/v1/auth/directory');
  await bob.getByLabel('Display name', { exact: true }).fill('Bob B.');
  await bob.getByRole('button', { name: 'Save profile', exact: true }).click();
  await refetched;
  await expect(bob.getByLabel('Display name', { exact: true })).toHaveValue('Bob B.');
  await expect(bob.getByRole('button', { name: 'Save profile', exact: true })).toBeDisabled();
  await expect(saveGrants).toBeVisible();
});

test('an administrator confirming with a passkey at the new address finishes a dashboard move', async ({ page, daemon, account }) => {
  void account;
  // As after a move to the address the fixture serves.
  const database = new DatabaseSync(join(daemon.directory, 'db'));
  database.prepare(`INSERT INTO dashboard_moves(id, destination, previous_public_url, enrollment_id, started_at_ms)
    VALUES (1, ?, 'https://piqueld.example.ts.net', 'link', 0)`).run(daemon.origin);
  database.close();
  const pending = async () => (await call(page, 'GET', 'system/addresses') as Schemas['Addresses']).dashboard_move;
  expect(await pending()).toMatchObject({ from: 'https://piqueld.example.ts.net', to: daemon.origin });
  await page.reload();
  const notice = page.getByRole('status').filter({ hasText: 'Finish moving the dashboard' });
  await expect(notice).toContainText('piquelctl addresses rollback');
  await notice.getByRole('button', { name: 'Confirm with passkey', exact: true }).click();
  await expect(notice).toBeHidden();
  expect(await pending()).toBeUndefined();
});
