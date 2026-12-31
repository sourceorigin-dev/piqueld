import { apply, confirmPasskey, expect, invite, register, webManifest } from '../fixtures.js';
import { test, shoot } from './docs.js';

test('review access before approving an MCP client', async ({ page, daemon, passkeys, request }) => {
  void passkeys;
  await register(page, daemon.setup, 'alice');
  await confirmPasskey(page);
  const { app: blog } = await apply(page, webManifest('blog'));
  const limited = await invite(page, [{ permission: 'apps:deploy', applications: [blog] }]);
  const redirect = 'http://localhost/callback';
  const registration = await request.post(daemon.origin + '/oauth/register', {
    data: {
      client_name: 'Local client', redirect_uris: [redirect], token_endpoint_auth_method: 'none',
      grant_types: ['authorization_code', 'refresh_token'], response_types: ['code'],
    },
  });
  expect(registration.status()).toBe(201);
  const params = new URLSearchParams({
    client_id: (await registration.json()).client_id, redirect_uri: redirect,
    resource: daemon.origin + '/api/v1/mcp', response_type: 'code',
    code_challenge: 'A'.repeat(43), code_challenge_method: 'S256', state: 'example',
  });
  await page.route('**/api/v1/auth/oauth/client', async route => {
    const response = await route.fetch();
    const client = await response.json();
    const origin = 'https://mcp.example.com';
    client.resource = origin + '/api/v1/mcp';
    const deny = new URL(client.deny_url);
    if (deny.searchParams.has('iss')) deny.searchParams.set('iss', origin);
    client.deny_url = deny.href;
    await route.fulfill({ response, json: client });
  });
  const consent = '/dashboard/oauth/authorize?' + params;
  await page.goto(consent);
  const impact = page.getByRole('region', { name: 'What this app can do' });
  await expect(impact).toContainText('Read runtime, build and job logs');
  await expect(impact).not.toContainText('production');
  const preset = page.getByLabel('Preset');
  await preset.selectOption('deploy');
  await expect(impact).toContainText('start and stop environments, including production');
  await expect(impact).toContainText('Deploy previews and read their logs');
  await expect(impact).not.toContainText('Read runtime, build and job logs');
  await preset.selectOption('developer');
  await expect(impact).toContainText('Cannot create applications');
  await expect(impact).toContainText('reads the application’s secrets');
  const scope = page.locator('label').filter({ hasText: 'Application permissions apply to every application' });
  await shoot(page, 'accounts/agent-consent', page.locator('.oauth-consent .form-actions').last(), scope);
  await page.getByRole('checkbox', { name: /apps:create/ }).check();
  await expect(impact).toContainText('Creation grants no extra access');

  await page.getByRole('checkbox', { name: /apps:delete/ }).check();
  await expect(impact).toContainText('Remove environments');
  await page.getByRole('checkbox', { name: /apps:write/ }).uncheck();
  await expect(impact).not.toContainText('Remove environments');
  await expect(impact).toContainText('Delete previews and their volumes');

  await register(page, limited, 'bob');
  await page.goto(consent);
  await expect(impact.getByText('blog', { exact: true })).toBeVisible();
  await expect(impact).toContainText('secret names');
  await expect(impact).not.toContainText('Logs can contain sensitive data');
  await preset.selectOption('developer');
  await expect(impact).toContainText('including production');
  await expect(impact.getByText('blog', { exact: true })).toBeVisible();
  await expect(impact).not.toContainText('Edit configuration');
  await expect(impact).not.toContainText('future applications');
  await expect(impact).not.toContainText('reads the application’s secrets');
});
