import { finishRegistration, applicationTab, environmentTab, serviceTab, expect } from '../fixtures.js';
import { test, accountForm, onboardingSteps, createApplication, environment, newApplication, overview, saveChanges, shoot } from './docs.js';

// docs/user/getting-started: the first account, then the first application,
// created in the dashboard.
test('getting started', async ({ page, daemon, passkeys }) => {
  void passkeys;
  await onboardingSteps(page, daemon.setup);
  await accountForm(page, daemon.setup);
  await shoot(page, 'getting-started/create-account');
  await page.getByRole('button', { name: 'Create account with a passkey', exact: true }).click();
  await expect(page.getByRole('heading', { name: "You're all set", exact: true })).toBeVisible();
  await shoot(page, 'getting-started/next-steps');
  await finishRegistration(page);

  await newApplication(page, 'hello');
  await shoot(page, 'getting-started/new-application');
  await createApplication(page, 'hello');
  await applicationTab(page, 'Services').click();
  await page.getByRole('button', { name: 'Add service', exact: true }).first().click();
  const dialog = page.getByRole('dialog', { name: 'Add service' });
  await dialog.getByLabel('Service name', { exact: true }).fill('web');
  await dialog.getByLabel('Container image', { exact: true }).fill('nginx:alpine');
  await shoot(page, 'getting-started/add-service');
  await dialog.getByRole('button', { name: 'Add service', exact: true }).click();
  await expect(dialog).toBeHidden();
  await page.locator('a.list-row', { hasText: 'web' }).click();
  await serviceTab(page, 'Rollout').click();
  await page.getByRole('button', { name: 'Show Health check', exact: true }).click();
  await page.getByRole('combobox', { name: 'Check type', exact: true }).selectOption({ label: 'HTTP' });
  await page.getByLabel('Port', { exact: true }).fill('80');
  await page.getByLabel('Path', { exact: true }).fill('/');
  await shoot(page, 'getting-started/health-check', page.getByLabel('Path', { exact: true }));
  await saveChanges(page);
  await page.locator('.breadcrumb').getByRole('link', { name: 'hello', exact: true }).click();
  await page.getByRole('button', { name: 'Preview', exact: true }).click();
  const plan = page.getByRole('dialog', { name: 'Deployment preview' });
  await expect(plan).toContainText('nginx:alpine');
  await shoot(page, 'getting-started/deployment-preview');
  await plan.getByRole('button', { name: 'Deploy to production', exact: true }).click();
  // Its deployments show once the daemon accepted it: leaving sooner could
  // cancel the request.
  await expect(environmentTab(page, 'Deployments')).toHaveAttribute('aria-selected', 'true');

  await overview(page);
  await shoot(page, 'getting-started/overview', page.getByRole('region', { name: 'System status' }));
  await environment(page, 'hello', 'production');
  await shoot(page, 'getting-started/environment', page.getByRole('region', { name: 'Observed services' }));
});
