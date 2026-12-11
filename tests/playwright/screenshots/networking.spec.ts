import { register, call, card, environmentTab, rewrite, webManifest } from '../fixtures.js';
import { test, environment, manifest, Piquelctl, routes, shoot, source } from './docs.js';

// docs/user/networking: hello from the first application, with the route its
// guide adds, then notes, an application that deploys on push with a webhook,
// and the dialog adding a DNS provider.
test('networking', async ({ page, daemon, cli, passkeys }) => {
  void passkeys;
  await register(page, daemon.setup, 'alice');
  const piquelctl = await Piquelctl.signIn(page, cli);
  await piquelctl.apply(await manifest('user/getting-started/first-app.md'));
  await piquelctl.runFrom('user/networking/routes.md', 'app route add');
  await routes(page, 'hello');
  await shoot(page, 'networking/routes-tab', card(page, 'Routes'));

  await environment(page, 'hello', 'production');
  await environmentTab(page, 'Settings').click();
  const visibility = card(page, 'Visibility');
  const ceiling = visibility.getByRole('combobox', { name: 'Route visibility' });
  await ceiling.selectOption('private');
  await shoot(page, 'networking/environment-visibility', visibility);
  // Unsaved, the edit would hold the reader on this page.
  await ceiling.selectOption('public');

  await call(page, 'POST', 'applications/apply', {
    manifest: webManifest('notes', {
      manifest: { path: 'app.toml', sync: { mode: 'webhook' }, repository: { url: 'https://github.com/example/notes.git', branch: 'main' } },
    }),
    expected_generation: 0,
  });
  await source(page, 'notes');
  await shoot(page, 'networking/webhook-card', card(page, 'GitHub webhook'));

  // Under the dialog, the host's settings name this run's directories and
  // port, never the same: leave them out.
  await rewrite(page, '/api/v1/system/configuration', data => { data.groups = {}; });
  await page.goto('/dashboard/settings');
  await card(page, 'DNS providers').getByRole('button', { name: 'Add provider' }).click();
  const dialog = page.getByRole('dialog', { name: 'Add DNS provider' });
  await dialog.getByRole('textbox', { name: 'Name' }).fill('cloudflare');
  await shoot(page, 'networking/dns-provider');
});
