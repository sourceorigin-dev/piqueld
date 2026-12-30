import { test, expect, apply, auth, call, invite, refusal, register, rewrite, webManifest, type Schemas } from '../fixtures.js';
import type { Page, Route } from '@playwright/test';
/** The value of the overview's `label` metric tile. */
const metric = (page: Page, label: string) => page.locator('.metric', { hasText: label }).locator('strong');

test('the overview sums up applications by their least healthy environment', async ({ page, account }) => {
  void account;
  const shop = await apply(page, webManifest('shop'));
  const notes = await apply(page, webManifest('notes'));
  const blog = await apply(page, webManifest('blog'));
  const deployed = await call(page, 'POST', `environments/${shop.env}/deploy?expected_generation=${shop.generation}`);
  await call(page, 'POST', `environments/${notes.env}/deploy?expected_generation=${notes.generation}`);
  const staging = await call(page, 'POST', `applications/${shop.app}/environments`, { name: 'staging', expected_generation: shop.generation });
  // The fixture never deploys: the listing reports each environment's state instead.
  const states: Record<string, [string, string | null]> = {
    [shop.env]: ['ready', null],
    [staging.id as string]: ['failed', 'image pull failed'],
    [notes.env]: ['ready', null],
    [blog.env]: ['degraded', null],
  };
  await rewrite(page, '/api/v1/applications', data => {
    for (const application of data.items) {
      for (const environment of application.environments) {
        const [state, message] = states[environment.id];
        environment.status = { ...environment.status, environment_id: environment.id, state, message };
      }
    }
  });
  await rewrite(page, '/api/v1/overview', data => {
    data.problem_count = 2;
    data.problems = [
      { application_id: shop.app, application: 'shop', environment_id: staging.id, environment: 'staging',
        preview: false, kind: 'deployment_failed', reason: 'image pull failed', observed_at_ms: Date.now(),
        operation_id: 'operation-failed', attempt: 1 },
      { application_id: blog.app, application: 'blog', environment_id: blog.env, environment: 'production',
        preview: false, kind: 'unhealthy', reason: 'A service is missing or has not converged', observed_at_ms: Date.now() },
    ];
  });
  // The listing carries every environment's status and latest deployment.
  const perEnvironment: string[] = [];
  page.on('request', request => {
    const path = new URL(request.url()).pathname;
    if (path.startsWith('/api/v1/environments/')) perEnvironment.push(path);
  });

  await page.goto('/dashboard/');
  await expect(metric(page, 'Applications')).toHaveText('3');
  await expect(metric(page, 'Healthy')).toHaveText('1');
  await expect(metric(page, 'Needs attention')).toHaveText('2');
  const attention = page.getByRole('region', { name: 'Environments needing attention' });
  await expect(attention.getByRole('link')).toHaveCount(2);
  await expect(attention.getByRole('link', { name: /image pull failed/ }))
    .toHaveAttribute('href', `/dashboard/applications/${shop.app}/environments/${staging.id}/deployments/operation-failed`);
  const recent = page.locator('section', { has: page.getByRole('heading', { name: 'Recent deployments', exact: true }) });
  await expect(recent.getByRole('row')).toHaveCount(3);
  expect(perEnvironment).toEqual([]);
  await expect(recent.getByRole('link', { name: 'shop', exact: true }))
    .toHaveAttribute('href', `/dashboard/applications/${shop.app}/environments/${shop.env}/deployments/${deployed.operation_id}`);

  await page.getByRole('complementary').getByRole('link', { name: 'Applications', exact: true }).click();
  const row = (name: string) => page.locator('a.list-row', { hasText: name });
  await expect(row('shop')).toContainText('staging: image pull failed');
  await expect(row('shop').locator('.badge')).toHaveText('Failed');
  await expect(row('shop')).toContainText('Deployed');
  await expect(row('notes').locator('.badge')).toHaveText('Converged');
  await expect(row('blog').locator('.badge')).toHaveText('Degraded');
  await expect(row('blog')).toContainText('Never deployed');
  const find = page.getByRole('button', { name: 'Find applications' });
  await find.click();
  const search = page.getByRole('searchbox');
  await expect(search).toBeFocused();
  await search.fill('Staging');
  await expect(page.locator('a.list-row')).toHaveCount(1);
  await expect(row('shop')).toBeVisible();
  await search.press('Escape');
  await expect(find).toBeFocused();
  await expect(page.locator('a.list-row')).toHaveCount(3);
});

test('a failed refresh keeps the last successful view, marked stale, until one succeeds', async ({ page, account }) => {
  void account;
  await apply(page, webManifest('shop'));
  let failure: 'refused' | 'unreachable' | null = 'refused';
  await page.route(url => url.pathname === '/api/v1/system/status', (route: Route) => {
    if (failure === 'refused') return route.fulfill(refusal('maintenance window'));
    if (failure === 'unreachable') return route.abort('connectionrefused');
    return route.fallback();
  });
  const main = page.getByRole('main');
  const connection = page.getByRole('complementary').locator('.connection');
  const stale = page.getByText('Showing the last successful view; the latest refresh failed.', { exact: true });
  const refresh = async (next: typeof failure) => {
    failure = next;
    await page.getByRole('button', { name: 'Refresh', exact: true }).click();
  };

  // Without an earlier view there is nothing stale to show.
  await page.goto('/dashboard/');
  await expect(main.getByRole('alert').first()).toContainText(/Refresh failed\s*maintenance window/);
  await expect(connection).toHaveText('Request failed');
  await expect(stale).toBeHidden();
  await expect(metric(page, 'Applications')).toHaveText('0');

  await refresh(null);
  await expect(metric(page, 'Applications')).toHaveText('1');
  await expect(connection).toHaveText('Reachable');
  await expect(main.getByText('Refresh failed', { exact: true })).toHaveCount(0);
  // Readiness, like the applications, stays from the last successful view.
  const docker = main.locator('.status-list').getByText('Docker Engine', { exact: true });
  await expect(docker).toBeVisible();

  await refresh('refused');
  await expect(main.getByRole('alert').first()).toContainText(/Refresh failed\s*maintenance window/);
  await expect(stale).toBeVisible();
  await expect(metric(page, 'Applications')).toHaveText('1');
  await expect(docker).toBeVisible();

  await refresh('unreachable');
  await expect(main.getByRole('alert').first()).toContainText('Daemon unreachable');
  await expect(connection).toHaveText('Unreachable');
  await expect(stale).toBeVisible();

  await refresh(null);
  await expect(connection).toHaveText('Reachable');
  await expect(stale).toBeHidden();
  await expect(main.getByText('Daemon unreachable', { exact: true })).toHaveCount(0);
});

test('hidden setup items follow the account to another browser, not to another account', async ({ page, account, browser }) => {
  const link = await invite(page, [{ permission: 'system:read' }]);
  const checklist = (on: Page) => on.getByRole('region', { name: 'Finish setting up' });
  const hidden = async (on: Page) => {
    const session = await auth<Schemas['Session']>(on, 'me');
    if (!('user' in session)) throw new Error('the host operator hides nothing');
    return (await auth<Schemas['HiddenSetupItems']>(on, `accounts/${session.user.id}/hidden-setup-items`)).items;
  };
  const states: Record<string, string> = { telemetry: 'unconfigured', builder: 'unconfigured', github_app: 'pending' };
  const checks = (on: Page) => rewrite(on, '/api/v1/system/checks', data => {
    for (const check of data.features) check.state = states[check.id] ?? 'ready';
  });
  await checks(page);
  // An earlier dashboard kept hidden items in the browser.
  const key = `piqueld.setup.dismissed.${account.id}`;
  await page.evaluate(key => localStorage.setItem(key, 'telemetry'), key);
  await page.goto('/dashboard/');
  await expect(checklist(page)).toContainText('4 of 6 done, 1 in progress.');
  await expect(checklist(page)).not.toContainText('Telemetry export');
  expect(await page.evaluate(key => localStorage.getItem(key), key)).toBeNull();
  await checklist(page).getByRole('button', { name: 'Not needed: Build machine' }).click();
  await expect(checklist(page)).toContainText('4 of 5 done, 1 in progress.');
  await checklist(page).getByRole('button', { name: 'Hide: GitHub App' }).click();
  await expect(checklist(page)).toHaveCount(0);

  const { cookies } = await page.context().storageState();
  const other = await browser.newContext({ baseURL: new URL(page.url()).origin });
  try {
    await other.addCookies(cookies);
    const second = await other.newPage();
    states.builder = 'degraded';
    await checks(second);
    await second.goto('/dashboard/');
    // Only what fails comes back, and it can't be hidden.
    await expect(checklist(second).getByRole('listitem')).toHaveText([/Build machine/]);
    await expect(checklist(second).getByRole('button', { name: /^(Not needed|Hide)/ })).toHaveCount(0);
    await second.goto('/dashboard/settings');
    await second.getByRole('button', { name: 'Show hidden setup items' }).click();
    await expect(checklist(second).getByRole('listitem')).toHaveCount(3);
    await checklist(second).getByRole('button', { name: 'Not needed: Telemetry export' }).click();
    await expect(checklist(second).getByRole('listitem')).toHaveCount(2);
  } finally { await other.close(); }
  expect(await hidden(page)).toEqual(['telemetry']);

  await register(page, link, 'bob');
  await expect(checklist(page).getByRole('listitem')).toHaveCount(3);
  expect(await hidden(page)).toEqual([]);
});

for (const list of ['with items', 'already empty']) {
  test(`showing every setup item again beats an import on its way from another browser, the daemon's list ${list}`, async ({ page, account, browser }) => {
    const path = `/api/v1/auth/accounts/${account.id}/hidden-setup-items`;
    const hidden = async () => (await auth<Schemas['HiddenSetupItems']>(page, `accounts/${account.id}/hidden-setup-items`)).items;
    const checklist = (on: Page) => on.getByRole('region', { name: 'Finish setting up' });
    const checks = (on: Page) => rewrite(on, '/api/v1/system/checks', data => {
      for (const check of data.features) check.state = ['telemetry', 'builder'].includes(check.id) ? 'unconfigured' : 'ready';
    });
    await checks(page);
    await page.goto('/dashboard/');
    if (list === 'with items') {
      await checklist(page).getByRole('button', { name: 'Not needed: Telemetry export' }).click();
      await expect(checklist(page).getByRole('listitem')).toHaveText([/Build machine/]);
    } else {
      await expect(checklist(page).getByRole('listitem')).toHaveCount(2);
      // Settings read the list before it was emptied.
      await page.route(url => url.pathname === path, route => route.fulfill({ json: { items: ['telemetry'] } }), { times: 1 });
    }
    await page.goto('/dashboard/settings');
    const show = page.getByRole('button', { name: 'Show hidden setup items' });
    await expect(show).toBeVisible();
    expect(await hidden()).toEqual(list === 'with items' ? ['telemetry'] : []);

    const { cookies } = await page.context().storageState();
    const old = await browser.newContext({ baseURL: new URL(page.url()).origin });
    try {
      await old.addCookies(cookies);
      await old.addInitScript(([key, items]) => {
        if (!sessionStorage.getItem('seeded')) localStorage.setItem(key, items);
        sessionStorage.setItem('seeded', 'yes');
      }, [`piqueld.setup.dismissed.${account.id}`, 'builder,telemetry'] as const);
      const second = await old.newPage();
      await checks(second);
      // The import leaves the old browser, but reaches the daemon only once
      // `arrive` is called.
      let arrive = () => {};
      const sent = new Promise<void>(resolve => {
        void second.route(url => url.pathname.startsWith(path), async route => {
          const arrives = new Promise<void>(release => { arrive = release; });
          resolve();
          await arrives;
          await route.continue();
        }, { times: 1 });
      });
      await second.goto('/dashboard/');
      await sent;

      await show.click();
      await expect(checklist(page).getByRole('listitem')).toHaveCount(2);
      expect(await hidden()).toEqual([]);
      arrive();
      await expect(checklist(second).getByRole('listitem')).toHaveCount(2);
      expect(await hidden()).toEqual([]);
      expect(await second.evaluate(key => localStorage.getItem(key), `piqueld.setup.dismissed.${account.id}`)).toBeNull();

      await checklist(second).getByRole('button', { name: 'Not needed: Build machine' }).click();
      await expect(checklist(second).getByRole('listitem')).toHaveText([/Telemetry export/]);
      expect(await hidden()).toEqual(['builder']);
    } finally { await old.close(); }
  });
}
