import type { Page } from '@playwright/test';
import { expect, applicationTab, card, deploymentRows, environmentTab, openDeployment, rewrite, submitRegistration, title } from '../fixtures.js';
import { test, accountForm, application, createApplication, environment, manifest, saveChanges, service, shoot, shootForSite, steadyDeployment, Piquelctl } from './docs.js';

const guides = 'user/applications';

/** Shows every finished build or job run lasting `milliseconds`: the fake
 * engine takes a few milliseconds, never the same number. With `bytes`, also
 * shows its output that size, for output that names a temporary directory. */
const lasting = (page: Page, milliseconds: number, bytes?: number) => rewrite(page, '/api/v1/builds', data => {
  for (const build of data.items) {
    build.finished_at_ms &&= build.started_at_ms + milliseconds;
    if (bytes !== undefined) build.log_bytes = bytes;
  }
});

/** Shows the output of build or job run `id` as captured at the time
 * `shoot` shows dates at, its text changed by `edit`. */
const output = (page: Page, id: number, edit = (text: string) => text) => rewrite(page, `/api/v1/builds/${id}/logs`, data => {
  for (const chunk of data.items) {
    chunk.text = edit(chunk.text);
    chunk.timestamp_ms = Date.UTC(2026, 9, 24, 9, 41, 7);
  }
});

// docs/user/applications: building images from Git, deploying on push,
// environments, and previews, each continuing from the one before.
test('shipping applications', async ({ page, daemon, cli, passkeys, gitHost }) => {
  // It builds an image and deploys two applications and three previews,
  // which takes over a minute on a busy machine.
  test.slow();
  void passkeys;
  await accountForm(page, daemon.setup);
  await submitRegistration(page);
  const piquelctl = await Piquelctl.signIn(page, cli);

  // Building images from Git: welcome builds its repository's Dockerfile.
  const welcome = await gitHost.create('https://github.com/docker/welcome-to-docker.git');
  await welcome.push('main', { Dockerfile: 'FROM node:22-alpine\nWORKDIR /app\nCOPY . .\nCMD ["serve", "-s", "build"]\n' });
  await piquelctl.apply(await manifest(`${guides}/git-builds.md`));
  await service(page, 'welcome', 'web', 'Image & process');
  await page.getByRole('button', { name: 'Show Source & scaling', exact: true }).click();
  await shoot(page, 'applications/service-git-source', page.getByLabel('Dockerfile path', { exact: true }));
  await lasting(page, 51_300, 144);
  // Its output names the checkout's random directory: show it where a host
  // keeps it.
  await output(page, 1, text => text.replace(/\/\S+\/checkouts\/checkout-\w+/, '/var/lib/piqueld/checkouts/checkout-k3Zq8P'));
  await application(page, 'welcome', 'Releases');
  await page.getByRole('button', { name: /Build #1/ }).click();
  await shoot(page, 'applications/build-output', page.getByText('Retained output', { exact: true }));

  // Deploying on push: blog, created and connected to its repository in the
  // dashboard, polls it, then GitHub reports its pushes.
  const blog = await gitHost.create('https://github.com/example/blog.git');
  const site = { Dockerfile: 'FROM nginx:alpine\nCOPY index.html /usr/share/nginx/html/\n', 'index.html': '<h1>Blog</h1>\n' };
  const pushed = `${guides}/deploy-on-push.md`;
  await blog.push('main', { ...site, 'infra/piqueld.toml': await manifest(pushed, 'Keep the manifest in the repository') });
  await createApplication(page, 'blog');
  await applicationTab(page, 'Settings').click();
  await page.getByRole('button', { name: 'Connect repository' }).click();
  await page.getByLabel('Repository', { exact: true }).fill('https://github.com/example/blog.git');
  await page.getByLabel('Branch', { exact: true }).fill('main');
  await page.getByLabel('Manifest path', { exact: true }).fill('infra/piqueld.toml');
  await shoot(page, 'applications/repository-connect');
  await saveChanges(page);
  await piquelctl.run(['app', 'deploy', 'blog', '--yes']);
  await rewrite(page, '/api/v1/github', data => {
    data.app = { id: 1048576, slug: 'piqueld-a1b2c3d4', name: 'piqueld-a1b2c3d4', owner: 'example', organization: true, webhook: true, connected_at_ms: Date.now() - 3 * 60_000 };
  });
  await application(page, 'blog', 'Settings');
  const sync = page.getByRole('combobox', { name: 'Deploy on push', exact: true });
  await page.getByRole('button', { name: 'Edit repository' }).click();
  await sync.selectOption('webhook');
  await saveChanges(page);
  const repository = card(page, 'Repository manifest');
  await expect(repository.getByRole('link', { name: 'Choose repositories', exact: true })).toBeVisible();
  await shoot(page, 'applications/repository-webhook', repository);
  await page.getByRole('button', { name: 'Edit repository' }).click();
  await sync.selectOption('poll');
  await page.getByLabel('Poll interval (seconds)', { exact: true }).fill('120');
  await saveChanges(page);
  await environment(page, 'blog', 'production');
  await environmentTab(page, 'Settings').click();
  await shoot(page, 'applications/environment-sync', card(page, 'Source'));

  // Environments: blog again, connected with piquelctl, building on staging
  // and promoting to production.
  await piquelctl.run(['app', 'delete', 'blog', '--yes']);
  const staged = await manifest(`${guides}/environments.md`, 'Set up staging and production');
  await blog.push('main', { 'infra/piqueld.toml': staged });
  await piquelctl.run(['app', 'create', 'blog', '--yes']);
  await piquelctl.run(['app', 'repository', 'connect', 'blog', 'https://github.com/example/blog.git', 'infra/piqueld.toml', '--sync', 'poll', '--interval', '120', '--yes']);
  await piquelctl.run(['env', 'create', 'blog', 'staging', '--yes']);
  await piquelctl.run(['env', 'deploy', 'blog', 'staging', '--yes']);
  await piquelctl.run(['env', 'promote', 'blog', 'production', '--yes']);
  await environment(page, 'blog', 'production');
  await environmentTab(page, 'Settings').click();
  await shoot(page, 'applications/environment-source', card(page, 'Source'));
  await application(page, 'blog', 'Overview');
  const environments = page.getByRole('list', { name: 'Environments' });
  await shoot(page, 'applications/environments', environments);
  await shootForSite(page, environments);

  // Previews: two of feat/login, the first created in the dashboard and
  // deploying local changes, and one of feat/search, merged and deleted since.
  const previewed = `${staged}\n${await manifest(`${guides}/previews.md`, 'Preview a branch')}`;
  await blog.push('feat/login', { 'infra/piqueld.toml': previewed, 'login.html': '<h1>Sign in</h1>\n' }, 'main');
  await blog.push('feat/search', { 'search.html': '<h1>Search</h1>\n' }, 'feat/login');
  await application(page, 'blog', 'Overview');
  await page.getByRole('button', { name: 'New preview', exact: true }).click();
  const create = page.getByRole('dialog', { name: 'Create preview' });
  await create.getByLabel('Branch', { exact: true }).fill('feat/login');
  await shoot(page, 'applications/preview-create');
  await create.getByRole('button', { name: 'Create preview', exact: true }).click();
  await expect(title(page)).toHaveText(/blog-feat-login/);
  await expect(page.getByRole('main')).toContainText(/succeeded/i);
  await piquelctl.run(['preview', 'create', 'blog', '--branch', 'feat/login', '--slot', 'agent-2']);
  await piquelctl.run(['preview', 'create', 'blog', '--branch', 'feat/search']);
  await blog.git('switch', 'feat/login');
  await blog.write({ 'index.html': '<h1>Blog</h1>\n<a href="/draft.html">Draft</a>\n', 'draft.html': '<h1>Draft</h1>\n' });
  await piquelctl.run(['preview', 'deploy', 'blog', '--local'], blog.directory);
  await blog.git('push', 'origin', '--delete', 'feat/search');
  await application(page, 'blog', 'Overview');
  const previews = page.getByRole('list', { name: 'Previews' });
  await expect(previews.getByRole('listitem')).toHaveCount(3);
  await expect(previews).toContainText(/gone/i);
  await shoot(page, 'applications/previews', previews);
  await previews.getByRole('listitem').filter({ hasText: /local/i }).getByRole('link').first().click();
  await expect(title(page)).toHaveText(/blog-feat-login/);
  await shoot(page, 'applications/preview-local');
});

// docs/user/applications: the services, secrets, volumes and files of notes,
// then the job of reader, the link from auth to notes, and a command in
// notes, from piquelctl and the Terminal tab, each continuing from the one
// before.
test('configuring applications', async ({ page, daemon, cli, passkeys }) => {
  void passkeys;
  await accountForm(page, daemon.setup);
  await submitRegistration(page);
  const piquelctl = await Piquelctl.signIn(page, cli);

  // Configuring services.
  let notes = await manifest(`${guides}/services.md`);
  await piquelctl.apply(notes);
  await service(page, 'notes', 'web', 'Rollout');
  await page.getByRole('button', { name: 'Show Health check', exact: true }).click();
  await shoot(page, 'applications/service-health-check', page.getByLabel('Retries', { exact: true }));

  // Secrets and variables: smtp-password, stored and mounted in web.
  await piquelctl.run(['app', 'secret', 'notes', 'set', 'smtp-password', '--file', await piquelctl.write('smtp-password', 'correct horse battery staple'), '--yes']);
  notes = notes.replace('depends_on = ["db"]\n', `depends_on = ["db"]

[spec.services.environment]
SMTP_PASSWORD_FILE = "/run/secrets/smtp-password"

[[spec.services.secrets]]
name = "smtp-password"
target = "/run/secrets/smtp-password"
`);
  await piquelctl.apply(notes);
  await application(page, 'notes', 'Configuration');
  await shoot(page, 'applications/application-secrets', card(page, 'Secret store'), card(page, 'Secret store'));
  await environment(page, 'notes', 'production');
  await environmentTab(page, 'Settings').click();
  await shoot(page, 'applications/environment-secrets', card(page, 'Secret store'), card(page, 'Mounted secrets'));

  // Volumes and files: db keeps its data in a volume, and web mounts its
  // configuration.
  notes = notes.replace('start_period_seconds = 30\n', `start_period_seconds = 30

[[spec.services.mounts]]
volume = "data"
target = "/var/lib/postgresql/data"
`).replace('path = "/"\n', `path = "/"

[[spec.services.files]]
target = "/etc/nginx/conf.d/default.conf"
content = """
server {
    listen 80;
    location / {
        root /usr/share/nginx/html;
    }
}
"""
`) + '\n[[spec.volumes]]\nname = "data"\n';
  await piquelctl.apply(notes);
  await service(page, 'notes', 'db', 'Configuration');
  await page.getByRole('button', { name: 'Show Volume mounts', exact: true }).click();
  await shoot(page, 'applications/volume-mounts', card(page, 'Volume mounts'), card(page, 'Volume mounts'));

  // Running jobs: reader migrates its database before each rollout.
  const jobs = `${guides}/jobs.md`;
  let reader = await manifest(jobs, 'Set it up');
  await piquelctl.apply(reader, false);
  const password = 'a'.repeat(64);
  await piquelctl.run(['app', 'secret', 'reader', 'set', 'db-password', '--file', await piquelctl.write('db-password', password), '--yes']);
  await piquelctl.run(['app', 'secret', 'reader', 'set', 'database-url', '--file', await piquelctl.write('database-url', `postgres://reader:${password}@db:5432/reader?sslmode=disable`), '--yes']);
  reader += `\n${await manifest(jobs, 'Set it up', 1)}`;
  await piquelctl.apply(reader);
  await application(page, 'reader', 'Services');
  await shoot(page, 'applications/jobs-tab', card(page, 'Jobs'));
  await lasting(page, 1_100);
  await output(page, 1);
  await application(page, 'reader', 'Releases');
  await page.getByRole('button', { name: /Job migrate #1/ }).click();
  await shoot(page, 'applications/job-run', page.getByText('Retained output', { exact: true }));

  // Connecting applications: auth exports api to notes.
  await piquelctl.apply(await manifest(`${guides}/links.md`, 'Set it up'));
  notes += `\n${await manifest(`${guides}/links.md`, 'Set it up', 1)}`;
  await piquelctl.apply(notes);
  await application(page, 'auth', 'Networking');
  await shoot(page, 'applications/links-tab', card(page, 'Imports'), page.getByRole('heading', { name: 'Links', exact: true }));
  await environment(page, 'notes', 'production');
  await shoot(page, 'applications/environment-links', card(page, 'Links'));

  // Running commands: a database console command in db.
  await piquelctl.run(['app', 'exec', 'notes', 'db', '--', 'psql', '-U', 'notes', '-c', "SELECT pg_size_pretty(pg_database_size('notes'))"]);
  await environment(page, 'notes', 'production');
  await environmentTab(page, 'Events').click();
  await page.getByRole('combobox', { name: 'Event kind', exact: true }).selectOption('command_started');
  const started = page.locator('article.event', { hasText: 'Command started' });
  await expect(page.locator('article.event')).toHaveCount(1);
  await shoot(page, 'applications/command-events', started);
  // The terminal fits its screen to the window: size it as `shoot` will
  // first, so the screen doesn't redraw while it is saved.
  await page.setViewportSize({ width: 1280, height: 800 });
  await environmentTab(page, 'Terminal').click();
  await page.getByRole('combobox', { name: 'Service', exact: true }).selectOption('db');
  await page.getByLabel('Command', { exact: true }).fill('psql -U notes');
  await shoot(page, 'applications/terminal');
});

// docs/user/applications/restore.md: hello, deployed again after its change,
// offers to restore its first deployment, and production chooses to roll back
// failed rollouts automatically.
test('restoring a deployment', async ({ page, daemon, cli, passkeys }) => {
  void passkeys;
  await accountForm(page, daemon.setup);
  await submitRegistration(page);
  const piquelctl = await Piquelctl.signIn(page, cli);
  await piquelctl.apply(await manifest('user/getting-started/first-app.md'));
  await piquelctl.run(['app', 'service', 'replicas', 'hello', 'web', '2', '--deploy', '--yes']);
  await environment(page, 'hello', 'production');
  await environmentTab(page, 'Deployments').click();
  const deployments = deploymentRows(page);
  await expect(deployments).toHaveCount(2);
  await steadyDeployment(page);
  await openDeployment(page, deployments.nth(1));
  await expect(page.getByRole('button', { name: 'Restore', exact: true })).toBeVisible();
  await expect(page.getByRole('complementary', { name: 'Live events' }).getByRole('listitem').first()).toBeVisible();
  await shoot(page, 'applications/restore', page.getByRole('region', { name: 'Deployment progress' }));
  await environment(page, 'hello', 'production');
  await environmentTab(page, 'Settings').click();
  const rollback = page.locator('section.card', { has: page.getByRole('heading', { name: 'Rollback' }) });
  await rollback.getByLabel('When a rollout fails').selectOption('automatic');
  await shoot(page, 'applications/rollback', rollback, rollback);
});

// docs/user/applications/github.md: the GitHub card before and after the app
// is connected. GitHub can't create an app for the test daemon, so the card
// is shown connected to the app the guide names, with what GitHub reports
// about it.
test('connecting GitHub', async ({ page, account }) => {
  void account;
  const webhookUrl = 'https://hooks.example.com/hooks/github';
  await rewrite(page, '/api/v1/github', data => { data.webhook_url = webhookUrl; });
  await page.goto('/dashboard/settings?tab=connections');
  const github = card(page, 'GitHub');
  await github.getByRole('button', { name: 'Connect GitHub' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByRole('radio', { name: 'Repository access and push delivery' })).toBeChecked();
  await shoot(page, 'applications/github-create');

  const connectedAt = Date.now() - 3 * 60_000;
  await rewrite(page, '/api/v1/github', data => {
    data.app = { id: 1048576, slug: 'piqueld-a1b2c3d4', name: 'piqueld-a1b2c3d4', owner: 'example', organization: true, webhook: true, connected_at_ms: connectedAt };
    data.webhook_url = webhookUrl;
    data.public_traffic = 'direct';
    data.last_delivery_ms = Date.now() - 60_000;
  });
  await page.route(url => url.pathname === '/api/v1/github/check', route => route.fulfill({
    json: {
      data: {
        installations: [{ account: 'example', all_repositories: false, push: true, suspended: false }],
        webhook_url: webhookUrl,
        latest_delivery: { delivered_at: '2026-12-10T09:42:13Z', event: 'push', status_code: 204, status: 'OK' },
      },
    },
  }));
  await page.reload();
  await expect(github.getByRole('link', { name: 'Choose repositories' })).toBeVisible();
  await expect(github.getByText('Delivered', { exact: true })).toBeVisible();
  await shoot(page, 'applications/github-connected', github, github);
});

// docs/user/applications/private-registries.md: a login added from the
// dashboard beside the one the fixture's configuration file sets.
test('registry logins', async ({ page, account }) => {
  void account;
  await page.goto('/dashboard/settings?tab=connections');
  const logins = card(page, 'Container registries');
  await logins.getByRole('button', { name: 'Add login', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Add registry login' });
  await dialog.getByLabel('Registry', { exact: true }).fill('ghcr.io');
  await dialog.getByLabel('Username', { exact: true }).fill('example-bot');
  await dialog.getByLabel('Password or access token', { exact: true }).fill('example-token');
  await dialog.getByRole('button', { name: 'Save login', exact: true }).click();
  await expect(logins.getByRole('row').filter({ hasText: 'ghcr.io' })).toContainText('example-bot');
  await shoot(page, 'applications/registry-logins', logins, logins);
});

// docs/user/applications/git-builds.md: adding a repository and inspecting
// its keys alongside a pinned repository. The test daemon contacts no server.
test('SSH repositories', async ({ page, account }) => {
  void account;
  const keys = [
    { key: 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl', fingerprint: 'SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU' },
    { key: 'ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBEmKSENjQEezOmxkZMy7opKgwFB9nkt5YRrYMjNuG5N87uRgg6CLrbo5wAdT/y6v0mKV0U2w0WZ2YB/++Tpockg=', fingerprint: 'SHA256:p2QAMXNIC1TJYWeIOttrVc98/R1BUFWu3/LiyKgUfQM' },
  ];
  await page.route(url => url.pathname === '/api/v1/system/ssh-hosts/github.com/scan', route => route.fulfill({ json: { data: keys } }));
  await page.goto('/dashboard/settings?tab=connections');
  const hosts = card(page, 'SSH repositories');
  await hosts.getByRole('button', { name: 'Add repository' }).click();
  const dialog = page.getByRole('dialog', { name: 'Add SSH repository' });
  await dialog.getByRole('textbox', { name: 'Repository', exact: true }).fill('git@github.com:example/notes.git');
  await dialog.getByRole('button', { name: 'Read from host' }).click();
  await expect(dialog.getByText(keys[0].fingerprint)).toBeVisible();
  await dialog.getByText('These fingerprints match the ones the host publishes', { exact: true }).click();
  await shoot(page, 'applications/ssh-host-add');
  await page.keyboard.press('Escape');

  await page.route(url => url.pathname === '/api/v1/system/ssh-repositories', route => route.fulfill({
    json: {
      data: [{
        trust_configured: true,
        repository: 'git@git.example.com:example/website.git',
        public_key: 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl website',
        host_keys: keys.slice(1),
        source: 'configured',
        overrides_stored: false,
      }, {
        trust_configured: false,
        repository: 'git@github.com:example/notes.git',
        public_key: 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGl8yN7rKqf3S4pW2mZcVb0dQe9TtJ1uXo6hRaLsYkPn piqueld',
        host_keys: keys,
        source: 'changed',
        overrides_stored: false,
      }],
    },
  }));
  await page.reload();
  await hosts.getByRole('button', { name: /example\/notes/ }).click();
  await expect(hosts.getByRole('button', { name: 'Copy public key' })).toBeVisible();
  await shoot(page, 'applications/ssh-hosts', hosts, hosts);
});
