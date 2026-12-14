import { register, card, environmentTab, rewrite } from '../fixtures.js';
import { test, environment, manifest, Piquelctl, routes, shoot } from './docs.js';

// docs/user/networking: hello from the first application, with the route its
// guide adds, and the dialog adding a DNS provider.
test('networking', async ({ page, daemon, cli, passkeys }) => {
  void passkeys;
  await register(page, daemon.setup, 'alice');
  const piquelctl = await Piquelctl.signIn(page, cli);
  await piquelctl.apply(await manifest('user/getting-started/first-app.md'));
  await piquelctl.runFrom('user/networking/routes.md', 'app route add');
  await routes(page, 'hello');
  await shoot(page, 'networking/routes-tab', card(page, 'Routes'));

  await rewrite(page, '/api/v1/system/readiness', data => {
    data.ingress.enabled = true;
    data.ingress.public = { mode: 'direct' };
    data.ingress.gateway = true;
    data.ingress.private.enabled = true;
    data.ingress.private.dns_name = 'piqueld-apps.tail1234.ts.net';
  });
  await page.reload();
  await card(page, 'Routes').getByRole('button', { name: 'Add route' }).click();
  const route = page.getByRole('dialog', { name: 'Add route' });
  await route.getByText('Tailnet', { exact: true }).click();
  await route.getByRole('combobox', { name: 'Service', exact: true }).selectOption('web');
  await route.getByRole('textbox', { name: 'Tailnet name' }).fill('notes');
  await shoot(page, 'networking/tailnet-route');
  await page.keyboard.press('Escape');
  await environment(page, 'hello', 'production');
  await environmentTab(page, 'Settings').click();
  const visibility = card(page, 'Visibility');
  const ceiling = visibility.getByRole('combobox', { name: 'Route visibility' });
  await ceiling.selectOption('private');
  await shoot(page, 'networking/environment-visibility', visibility);
  // Unsaved, the edit would hold the reader on this page.
  await ceiling.selectOption('public');
  // The Host tab stays in the page while hidden, and its settings name this
  // run's directories and port, never the same: leave them out.
  await rewrite(page, '/api/v1/system/configuration', data => { data.groups = {}; });
  await page.goto('/dashboard/settings?tab=integrations');
  await card(page, 'DNS providers').getByRole('button', { name: 'Add provider' }).click();
  const dialog = page.getByRole('dialog', { name: 'Add DNS provider' });
  await dialog.getByRole('textbox', { name: 'Name' }).fill('cloudflare');
  await shoot(page, 'networking/dns-provider');
});

test('tailnet connections', async ({ page, account }) => {
  void account;
  await rewrite(page, '/api/v1/system/configuration', data => { data.groups = {}; });
  await page.goto('/dashboard/settings');
  const ingress = card(page, 'Ingress');
  await shoot(page, 'networking/ingress', ingress, ingress);
  await page.getByRole('tab', { name: 'Integrations', exact: true }).click();
  await card(page, 'Tailnet').getByRole('button', { name: 'Connect' }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByRole('textbox', { name: 'Name' }).waitFor();
  await shoot(page, 'networking/tailnet-dedicated');
  await dialog.getByText('Shared', { exact: true }).click();
  await dialog.getByRole('textbox', { name: 'HTTPS port' }).waitFor();
  await shoot(page, 'networking/tailnet-shared');
  await page.keyboard.press('Escape');
  await card(page, 'Tailscale Services').getByRole('button', { name: 'Connect' }).click();
  await dialog.getByRole('textbox', { name: 'OAuth client ID' }).waitFor();
  await shoot(page, 'networking/tailnet-services');

  await rewrite(page, '/api/v1/system/tailnet-services', data => {
    Object.assign(data, {
      configured: true, source: 'changed', stored: true, oauth_client_id: 'k12345CNTRL',
      tag: 'tag:piqueld', status: { healthy: true, message: 'Connected' },
    });
  });
  await page.reload();
  const services = card(page, 'Tailscale Services');
  await services.getByText('Healthy', { exact: true }).waitFor();
  await shoot(page, 'networking/tailnet-connected', services, services);

  await rewrite(page, '/api/v1/system/tailnet', data => {
    Object.assign(data, {
      enabled: true, source: 'changed', hostname: 'piqueld', state: 'NeedsLogin',
      login_url: 'https://login.example.com/dashboard',
    });
  });
  await rewrite(page, '/api/v1/system/tailnet-services', data => {
    data.login_url = 'https://login.example.com/apps';
  });
  await page.reload();
  const dashboard = card(page, 'Tailnet');
  await dashboard.getByRole('link', { name: 'Log in to Tailscale' }).waitFor();
  await services.getByRole('link', { name: 'Log in the apps node' }).waitFor();
  await shoot(page, 'networking/tailnet-login', services, dashboard);
});
