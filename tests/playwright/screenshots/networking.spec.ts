import { register, card, environmentTab, rewrite } from '../fixtures.js';
import { test, environment, manifest, Piquelctl, routes, shoot } from './docs.js';

// docs/user/networking: hello from the first application, with the route its
// guide adds, the dialog adding a DNS provider, the one moving the
// dashboard, and the preview of public addresses.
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
  await page.goto('/dashboard/settings?tab=connections');
  await card(page, 'DNS providers').getByRole('button', { name: 'Add provider' }).click();
  const dialog = page.getByRole('dialog', { name: 'Add DNS provider' });
  await dialog.getByRole('textbox', { name: 'Name' }).fill('cloudflare');
  await shoot(page, 'networking/dns-provider');
  await page.keyboard.press('Escape');
  await page.getByRole('tab', { name: 'Networking', exact: true }).click();
  await card(page, 'Addresses').getByRole('button', { name: 'Move', exact: true }).click();
  const move = page.getByRole('dialog', { name: 'Move the dashboard' });
  await move.getByText('Your own domain', { exact: true }).click();
  await move.getByRole('textbox', { name: 'Hostname' }).fill('piqueld.example.com');
  await shoot(page, 'networking/dashboard-move');

  // This host's own addresses would show: suggest a documentation one, and
  // preview records as a provider managing example.com would.
  await rewrite(page, '/api/v1/system/public-dns', data => {
    data.public_traffic = 'direct';
    data.candidates = [{ address: '203.0.113.10', scope: 'public' }];
  });
  await page.route(url => url.pathname === '/api/v1/system/public-dns/addresses/check', route => route.fulfill({
    json: {
      data: {
        addresses: ['203.0.113.10'],
        public_traffic: 'direct',
        hidden: 0,
        hostnames: [
          {
            hostname: 'hello.example.com', serves: 'route', change: 'create', current: [],
            desired: ['A 203.0.113.10'], message: 'piqueld claims the name and creates the records.',
          },
          {
            hostname: 'hooks.example.com', serves: 'webhooks', change: 'update', current: ['A 198.51.100.7'],
            desired: ['A 203.0.113.10'], message: 'piqueld repoints the records it owns.',
          },
        ],
      },
    },
  }));
  await page.reload();
  await card(page, 'Public addresses').getByRole('button', { name: 'Change' }).click();
  const addresses = page.getByRole('dialog', { name: 'Public addresses' });
  await addresses.getByRole('button', { name: 'Use 203.0.113.10' }).click();
  await addresses.getByRole('button', { name: 'Preview changes' }).click();
  await addresses.getByRole('table').waitFor();
  await shoot(page, 'networking/public-addresses');
  await page.keyboard.press('Escape');

  await card(page, 'Certificate authority').getByRole('button', { name: 'Change' }).click();
  const authority = page.getByRole('dialog', { name: 'Certificate authority' });
  await authority.getByRole('textbox', { name: 'Email' }).fill('admin@example.com');
  await shoot(page, 'networking/certificate-authority');
});

test('tailnet connections', async ({ page, account }) => {
  void account;
  await page.goto('/dashboard/settings?tab=networking');
  const ingress = card(page, 'Ingress');
  await shoot(page, 'networking/ingress', ingress, ingress);
  await page.getByRole('tab', { name: 'Connections', exact: true }).click();
  const tailscale = card(page, 'Tailscale');
  await tailscale.getByRole('button', { name: 'Connect' }).click();
  const dialog = page.getByRole('dialog', { name: 'Connect Tailscale' });
  await dialog.getByRole('textbox', { name: 'Dashboard node name' }).waitFor();
  await shoot(page, 'networking/tailnet-dedicated');
  await dialog.getByText('Log nodes in with an OAuth client', { exact: true }).click();
  await dialog.getByRole('textbox', { name: 'OAuth client ID' }).waitFor();
  await shoot(page, 'networking/tailnet-services');
  await page.keyboard.press('Escape');

  const capability = (id: string, state: string, message: string) => ({ id, state, message });
  await rewrite(page, '/api/v1/system/tailscale', data => {
    Object.assign(data.dashboard, {
      enabled: true, source: 'changed', hostname: 'piqueld', state: 'Running', healthy: true,
      dns_name: 'piqueld.tail1234.ts.net.', url: 'https://piqueld.tail1234.ts.net',
      public_url_matches: true, message: 'Running',
    });
    Object.assign(data.services, {
      configured: true, source: 'changed', stored: true, oauth_client_id: 'k12345CNTRL',
      tag: 'tag:piqueld', status: { healthy: true, message: 'Tailscale API reachable; manages Services with tag:piqueld' },
    });
    data.capabilities = [
      capability('dashboard_node', 'ready', 'Serves the dashboard and API at https://piqueld.tail1234.ts.net'),
      capability('apps_node', 'ready', 'piqueld-apps.tail1234.ts.net. serves private routes'),
      capability('services', 'ready', 'Tailscale API reachable; manages Services with tag:piqueld'),
      capability('token_bindings', 'ready', 'Tokens and agents can be bound to a tailnet user or tag'),
    ];
  });
  await page.reload();
  await tailscale.getByRole('link', { name: 'https://piqueld.tail1234.ts.net' }).waitFor();
  await shoot(page, 'networking/tailnet-connected', tailscale, tailscale);
  await tailscale.getByRole('button', { name: 'Edit', exact: true }).click();
  await page.getByRole('dialog', { name: 'Edit Tailscale' }).getByRole('button', { name: 'Remove OAuth client' }).waitFor();
  await shoot(page, 'networking/tailnet-disconnect');
  await page.keyboard.press('Escape');

  await rewrite(page, '/api/v1/system/tailscale', data => {
    Object.assign(data.dashboard, {
      enabled: true, source: 'changed', hostname: 'piqueld', state: 'NeedsLogin',
      login_url: 'https://login.example.com/dashboard', message: 'Waiting for a Tailscale login',
    });
    data.services.login_url = 'https://login.example.com/apps';
    data.capabilities = [
      capability('dashboard_node', 'blocked', 'Waiting for a Tailscale login'),
      { ...capability('apps_node', 'blocked', 'The apps node waits for a Tailscale login'),
        next_step: 'Open its login link, or connect an OAuth client with a tag so piqueld logs it in.' },
      capability('services', 'unconfigured', 'No OAuth client: create Tailscale Services and log nodes in by hand'),
      capability('token_bindings', 'pending', 'Available once the dashboard node serves'),
    ];
  });
  await page.reload();
  await tailscale.getByRole('link', { name: 'Log in the dashboard node' }).waitFor();
  await tailscale.getByRole('link', { name: 'Log in the apps node' }).waitFor();
  await shoot(page, 'networking/tailnet-login', tailscale, tailscale);
});

test('host ports', async ({ page, cli, account }) => {
  void account;
  const piquelctl = await Piquelctl.signIn(page, cli);
  const mail = (await manifest('user/getting-started/first-app.md')).replace('name = "hello"', 'name = "mail"');
  await piquelctl.apply(mail, false);
  await piquelctl.run(['env', 'ports', 'mail', 'production', '587', '993']);
  await rewrite(page, '/api/v1/ports', data => {
    data.ipv4 = ['0.0.0.0:80', '0.0.0.0:443'];
    data.ipv6 = ['[::]:443'];
    data.private = [{
      application: 'mail', environment: 'mail-inbox', hostname: 'mail-inbox.tail1234.ts.net',
      port: 993, service: 'web', target: 1993, proxy_protocol: true,
    }];
  });
  await page.goto('/dashboard/settings?tab=ports');
  await shoot(page, 'networking/host-ports', card(page, 'TCP listeners'));
});
