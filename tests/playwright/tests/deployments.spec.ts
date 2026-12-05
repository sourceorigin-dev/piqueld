import {
  test, expect, auth, deployed, deploymentRows, deploymentTab, environmentTab, openDeployment, register, rewrite,
  serveDeployments,
  type Managed,
} from '../fixtures.js';
import type { Route } from '@playwright/test';

test('older deployments load once, and stay listed as the newest page is polled', async ({ page, account }) => {
  void account;
  const { app, env, deployment } = await deployed(page);
  // Deployment `n`: all are created at once, so the highest ID lists first.
  const numbered = (n: number, current = false) => ({
    ...deployment,
    operation: { ...deployment.operation, id: `operation-${String(n).padStart(32, '0')}`, generation: n },
    current_target: current,
  });
  let newest = [numbered(3, true), numbered(2)];
  // The older page repeats deployment 2, which moved down meanwhile.
  await serveDeployments(page, env, cursor => cursor === 'older'
    ? { items: [numbered(2), numbered(1)], next_cursor: null }
    : { items: newest, next_cursor: 'older' });

  await page.goto(`/dashboard/applications/${app}/environments/${env}`);
  await environmentTab(page, 'Deployments').click();
  const history = page.getByRole('region', { name: 'Deployment history' });
  const titles = deploymentRows(page).locator('.tag', { hasText: /^Revision/ });
  await expect(titles).toHaveText(['Revision 3', 'Revision 2']);
  const older = history.getByRole('button', { name: 'Load older deployments', exact: true });
  await older.click();
  await expect(titles).toHaveText(['Revision 3', 'Revision 2', 'Revision 1']);
  await expect(older).toBeHidden();

  // A newer deployment becomes the current target: polling adds it and
  // keeps the older pages, which stay exhausted, and moves the flag off #3.
  newest = [numbered(4, true)];
  await expect(titles).toHaveText(['Revision 4', 'Revision 3', 'Revision 2', 'Revision 1']);
  await expect(history.getByText('Current target', { exact: true })).toHaveCount(1);
  await expect(deploymentRows(page).filter({ hasText: 'Revision 4' })).toContainText('Current target');
  await expect(older).toBeHidden();
});

test('a deployment\'s page opens by its address, with its attempts, the running one first, and older ones on request', async ({ page, account }) => {
  void account;
  const { app, env, deployment } = await deployed(page);
  const id = deployment.operation.id as string;
  const running = { ...deployment, operation: { ...deployment.operation, attempt: 3, state: 'running' }, succeeded_at_ms: null };
  await serveDeployments(page, env, () => ({ items: [running], next_cursor: null }));
  // The page follows the running operation as its timeline has it.
  await page.route(url => url.pathname === `/api/v1/operations/${id}/timeline/stream`, (route: Route) =>
    route.fulfill({ contentType: 'text/event-stream', body: `event: timeline\ndata: ${JSON.stringify({ operation: running.operation, steps: [], cursor: 1 })}\n\n` }));
  // Retained outcomes of the attempts before it, one per page.
  const outcome = (attempt: number, error: Record<string, string | null>) =>
    ({ ...deployment.operation, attempt, state: 'failed', error_code: null, error_message: null, ...error });
  await page.route(url => url.pathname === `/api/v1/environments/${env}/deployments/${id}/attempts`, async (route: Route) => {
    const older = new URL(route.request().url()).searchParams.get('cursor') === 'older';
    await route.fulfill({ json: { data: older
      ? { items: [outcome(1, { error_message: 'registry unreachable' })], next_cursor: null }
      : { items: [outcome(2, { error_code: 'image_pull_failed', error_message: 'pull access denied' })], next_cursor: 'older' } } });
  });

  await page.goto(`/dashboard/applications/${app}/environments/${env}/deployments/${id}`);
  await deploymentTab(page, 'Details').click();
  await expect(page.getByText('Operation ID', { exact: true })).toBeVisible();
  await deploymentTab(page, 'Attempts').click();
  const card = page.getByRole('tabpanel', { name: 'Attempts' });
  const rows = card.locator('tbody tr');
  await expect(rows.locator('td.num')).toHaveText(['3', '2']);
  await expect(rows.nth(1)).toContainText('image_pull_failed: pull access denied');
  const older = card.getByRole('button', { name: 'Older attempts', exact: true });
  await older.click();
  await expect(rows.locator('td.num')).toHaveText(['3', '2', '1']);
  await expect(rows.nth(2)).toContainText('registry unreachable');
  await expect(older).toBeHidden();
});

test('a deployment\'s timeline lays its steps out by stage, and shows the one picked', async ({ page, account }) => {
  void account;
  const { app, env, deployment } = await deployed(page);
  const operation = { ...deployment.operation, state: 'succeeded', started_at_ms: 0, finished_at_ms: 40_000 };
  const step = (phase: string, resource: string, start: number, end: number, expected: number) => ({
    phase, resource, state: 'succeeded', action_id: `${phase}-${resource}`, attempt: 1,
    started_at_ms: start, finished_at_ms: end, retries: 0, expected_ms: expected,
  });
  const timeline = {
    operation,
    steps: [
      step('building_git', 'web', 0, 20_000, 25_000),
      step('ensure_service', 'web', 20_000, 21_000, 1_000),
      // Twice as long as usual, and stop-first: the old task stopped at
      // 22 s, before the new one ran at 25 s.
      {
        ...step('wait_for_service', 'web', 21_000, 40_000, 9_000),
        monitor_seconds: 5,
        tasks: [
          { id: 'old', slot: 1, current: false, state: 'shutdown', spans: [{ state: 'running', from_ms: 21_000 }, { state: 'shutdown', from_ms: 22_000 }] },
          { id: 'new', slot: 1, current: true, state: 'running', spans: [{ state: 'starting', from_ms: 22_000 }, { state: 'running', from_ms: 25_000 }] },
        ],
      },
    ],
    cursor: 42,
  };
  await serveDeployments(page, env, () => ({ items: [{ ...deployment, operation }], next_cursor: null }));
  const id = deployment.operation.id as string;
  await page.route(url => url.pathname === `/api/v1/operations/${id}/timeline/stream`, (route: Route) =>
    route.fulfill({ contentType: 'text/event-stream', body: `event: timeline\ndata: ${JSON.stringify(timeline)}\n\n` }));

  // A row of the Deployments tab opens the deployment's page, on its
  // timeline, and Back returns to the list.
  await page.goto(`/dashboard/applications/${app}/environments/${env}`);
  await environmentTab(page, 'Deployments').click();
  await openDeployment(page, deploymentRows(page).first());
  await expect(page).toHaveURL(`/dashboard/applications/${app}/environments/${env}/deployments/${id}`);
  await expect(deploymentTab(page, 'Timeline')).toHaveAttribute('aria-selected', 'true');
  const card = page.getByRole('tabpanel', { name: 'Timeline' });
  await expect(page.getByRole('region', { name: 'Deployment progress' })).toContainText('3/3 steps');
  await expect(card.locator('.waterfall-stage')).toHaveText(['Prepare', 'Roll out']);
  const steps = card.getByRole('list', { name: 'Steps' }).getByRole('button');
  await expect(steps).toHaveCount(3);
  await expect(steps.nth(0)).toContainText('Build web');
  await expect(steps.locator('.waterfall-duration')).toHaveText(['20.0 s', '1.0 s', '19.0 s']);
  await expect(steps.nth(2).locator('.waterfall-duration')).toHaveClass(/slow/);
  await expect(steps.nth(2).locator('.step-down')).toHaveCount(1);

  // The last step is shown until another is picked.
  const detail = card.getByRole('region', { name: 'Step detail' });
  await expect(detail.getByRole('heading')).toHaveText('Wait for service web');
  // Its tasks, old then new, and the time no task served.
  const lanes = detail.getByRole('list', { name: 'Swarm tasks' }).getByRole('listitem');
  await expect(lanes.locator('.task-name')).toHaveText(['web.1 old', 'web.1 new']);
  await expect(lanes.nth(1).locator('.task-stretch')).toHaveText(['starting', 'monitor', 'running']);
  await expect(detail).toContainText('Downtime 3.0 s: no web task served while its tasks were replaced.');
  await steps.nth(0).click();
  await expect(detail.getByRole('heading')).toHaveText('Build web');
  await expect(detail).toContainText('25.0 s');
  await detail.getByRole('button', { name: 'Follow live', exact: true }).click();
  await expect(detail.getByRole('heading')).toHaveText('Wait for service web');

  await page.goBack();
  await expect(environmentTab(page, 'Deployments')).toHaveAttribute('aria-selected', 'true');
  await expect(deploymentRows(page)).toHaveCount(1);
});

test('a job step shows the output of its own run, whose build starts just before it', async ({ page, account }) => {
  void account;
  const { app, env, deployment } = await deployed(page);
  const id = deployment.operation.id as string;
  const operation = { ...deployment.operation, state: 'succeeded', started_at_ms: 0, finished_at_ms: 20_000 };
  const timeline = {
    operation,
    steps: [{
      phase: 'run_job', resource: 'migrate', state: 'succeeded', action_id: 'job-2', attempt: 1,
      started_at_ms: 10_000, finished_at_ms: 15_000, retries: 0,
    }],
    cursor: 42,
  };
  await serveDeployments(page, env, () => ({ items: [{ ...deployment, operation }], next_cursor: null }));
  await page.route(url => url.pathname === `/api/v1/operations/${id}/timeline/stream`, (route: Route) =>
    route.fulfill({ contentType: 'text/event-stream', body: `event: timeline\ndata: ${JSON.stringify(timeline)}\n\n` }));
  const build = (number: number, started: number, finished: number) => ({
    id: number, environment_id: env, operation_id: id, service: 'web', job: 'migrate',
    source: { type: 'image', image: 'nginx:alpine' }, state: 'succeeded',
    started_at_ms: started, finished_at_ms: finished, log_bytes: 9, log_truncated: false, log_expired: false,
  });
  // The run's build is recorded a moment before its step starts; an earlier
  // run's ended before it.
  await page.route(url => url.pathname === '/api/v1/builds', (route: Route) =>
    route.fulfill({ json: { data: { items: [build(2, 9_999, 15_000), build(1, 1_000, 5_000)], next_cursor: null } } }));
  for (const [number, text] of [[2, 'migrated\n'], [1, 'earlier run\n']] as const) {
    await page.route(url => url.pathname === `/api/v1/builds/${number}/logs`, (route: Route) =>
      route.fulfill({ json: { data: { items: [{ offset: 0, timestamp_ms: 10_000, stream: 'stdout', text }], truncated: false, expired: false } } }));
  }

  await page.goto(`/dashboard/applications/${app}/environments/${env}/deployments/${id}`);
  const output = page.getByRole('region', { name: 'Output of Run job migrate' });
  await expect(output).toContainText('migrated');
  await expect(output).not.toContainText('earlier run');
});

test('a deployment\'s page reads it again once it ran again under its ID', async ({ page, account }) => {
  void account;
  const { app, env, deployment } = await deployed(page);
  const id = deployment.operation.id as string;
  const failed = { ...deployment.operation, state: 'failed', attempt: 1, started_at_ms: 0, finished_at_ms: 5_000 };
  // Started again, it ran and succeeded between two polls of the page.
  const rerun = { ...failed, state: 'succeeded', attempt: 2, finished_at_ms: 9_000 };
  let latest: Record<string, unknown> = failed;
  let reads = 0;
  await serveDeployments(page, env, () => ({ items: [{ ...deployment, operation: latest }], next_cursor: null }));
  page.on('request', request => {
    const url = new URL(request.url());
    if (url.pathname === `/api/v1/environments/${env}/deployments/${id}`) reads += 1;
  });
  await rewrite(page, `/api/v1/environments/${env}`, detail => { detail.latest_operation = latest; });
  await page.route(url => url.pathname === `/api/v1/operations/${id}/timeline/stream`, (route: Route) => {
    const timeline = { operation: latest, steps: [], cursor: latest.attempt };
    return route.fulfill({ contentType: 'text/event-stream', body: `event: timeline\ndata: ${JSON.stringify(timeline)}\n\n` });
  });

  await page.goto(`/dashboard/applications/${app}/environments/${env}/deployments/${id}`);
  await expect(page.getByRole('region', { name: 'Deployment progress' })).toBeVisible();
  await expect.poll(() => reads).toBe(1);
  latest = rerun;
  // Its record is read again for the rerun's outcome and flags.
  await expect.poll(() => reads, { timeout: 20_000 }).toBe(2);
});

test('a running deployment\'s progress shows on the Overview and Deployments tabs, from one stream', async ({ page, account }) => {
  void account;
  const { app, env, deployment } = await deployed(page);
  const id = deployment.operation.id as string;
  const now = Date.now();
  const operation = { ...deployment.operation, state: 'running', started_at_ms: now - 10_000, finished_at_ms: null };
  const timeline = {
    operation,
    steps: [
      { phase: 'resolving_image', resource: 'web', state: 'succeeded', action_id: 'resolve', attempt: 1,
        started_at_ms: now - 10_000, finished_at_ms: now - 9_000, retries: 0, expected_ms: 1_000 },
      { phase: 'ensure_service', resource: 'web', state: 'running', action_id: 'ensure', attempt: 1,
        started_at_ms: now - 9_000, retries: 0, expected_ms: 20_000 },
      { phase: 'wait_for_service', resource: 'web', state: 'planned', retries: 0, expected_ms: 10_000 },
    ],
    cursor: 7,
  };
  await serveDeployments(page, env, () => ({ items: [{ ...deployment, operation, succeeded_at_ms: null }], next_cursor: null }));
  await rewrite(page, `/api/v1/environments/${env}`, detail => { detail.latest_operation = operation; });
  let streams = 0;
  await page.route(url => url.pathname === `/api/v1/operations/${id}/timeline/stream`, (route: Route) => {
    streams += 1;
    return route.fulfill({ contentType: 'text/event-stream', body: `event: timeline\ndata: ${JSON.stringify(timeline)}\n\n` });
  });

  await page.goto(`/dashboard/applications/${app}/environments/${env}`);
  // The Overview shows it in brief, linking to its page, and nothing above
  // the tabs follows it.
  const running = page.getByRole('region', { name: 'Running deployment' });
  await expect(running).toContainText('Deploying');
  await expect(running).toContainText('1/3');
  await expect(running).toContainText('left');
  await expect(page.getByRole('region', { name: 'Deployment progress' })).toHaveCount(0);
  await environmentTab(page, 'Deployments').click();
  await expect(deploymentRows(page).first().locator('.progress-compact')).toContainText('1/3');
  expect(streams).toBe(1);
  await environmentTab(page, 'Overview').click();
  await running.getByRole('link').click();
  await expect(page).toHaveURL(`/dashboard/applications/${app}/environments/${env}/deployments/${id}`);
});

test('an overview says why its latest deployment failed, and offers the logs to those who may read them', async ({ page, account }) => {
  void account;
  const { app, env, deployment } = await deployed(page);
  await rewrite(page, `/api/v1/environments/${env}/detail`, data => {
    data.latest_operation = {
      ...deployment.operation, state: 'failed', attempt: 1, phase: 'wait_for_service', resource: 'web',
      error_message: 'web never became healthy',
    };
  });
  const overview = `/dashboard/applications/${app}/environments/${env}`;
  await page.goto(overview);
  const failure = page.getByRole('alert').filter({ hasText: 'Attempt 1 failed at Wait for service web' });
  await expect(failure).toContainText('web never became healthy');
  await failure.getByRole('button', { name: 'Open logs', exact: true }).click();
  await expect(environmentTab(page, 'Logs')).toHaveAttribute('aria-selected', 'true');

  // An account without logs:read has no Logs tab to open.
  const link = (await auth<Managed>(page, 'manage', { action: 'create_invitation', grants: [
    { permission: 'apps:read', applications: [app] },
  ] })).invitation_url;
  await register(page, link, 'bob');
  await page.goto(overview);
  await expect(failure.getByRole('link', { name: 'Open deployment', exact: true })).toBeVisible();
  await expect(failure.getByRole('button', { name: 'Open logs', exact: true })).toHaveCount(0);
});
