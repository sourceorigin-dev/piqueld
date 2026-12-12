import { register, card, environmentTab } from '../fixtures.js';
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

  await environment(page, 'hello', 'production');
  await environmentTab(page, 'Settings').click();
  const visibility = card(page, 'Visibility');
  const ceiling = visibility.getByRole('combobox', { name: 'Route visibility' });
  await ceiling.selectOption('private');
  await shoot(page, 'networking/environment-visibility', visibility);
  // Unsaved, the edit would hold the reader on this page.
  await ceiling.selectOption('public');
  await page.goto('/dashboard/settings?tab=integrations');
  await card(page, 'DNS providers').getByRole('button', { name: 'Add provider' }).click();
  const dialog = page.getByRole('dialog', { name: 'Add DNS provider' });
  await dialog.getByRole('textbox', { name: 'Name' }).fill('cloudflare');
  await shoot(page, 'networking/dns-provider');
});
