// Helpers for the documentation screenshots: each one brings the dashboard to
// a page, or state, a guide shows; `shoot` then saves it into docs/images,
// and `shootForSite` a part of it into apps/site.
import type { Locator, Page, Route } from '@playwright/test';
import { test as base, expect, accountRows, adminToken, confirmPasskey, fillRegistration, applicationTab, environmentTab, serviceTab, card, rewrite, title, chooseGrants, done, Process, type Cli } from '../fixtures.js';
import { createHash } from 'node:crypto';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { crc32 } from 'node:zlib';

const repository = new URL('../../../', import.meta.url);
const docs = new URL('docs/', repository);

/** Git repositories on this machine that the daemon and `piquelctl` reach
 * at the URLs the guides use, such as https://github.com/example/blog.git.
 * Commits have a fixed author and date, so they get the same IDs on every
 * run. */
export class GitHost {
  constructor(readonly root: string) {}

  /** The environment that sends every `https://` URL to the host, without
   * the machine's own Git configuration. */
  get env(): NodeJS.ProcessEnv {
    const author = { NAME: 'Alice', EMAIL: 'alice@example.com', DATE: '2026-10-24T09:41:07Z' };
    return {
      GIT_CONFIG_GLOBAL: '/dev/null',
      GIT_CONFIG_NOSYSTEM: '1',
      GIT_CONFIG_COUNT: '1',
      GIT_CONFIG_KEY_0: `url.file://${this.root}/.insteadOf`,
      GIT_CONFIG_VALUE_0: 'https://',
      ...Object.fromEntries(Object.entries(author).flatMap(([key, value]) => [[`GIT_AUTHOR_${key}`, value], [`GIT_COMMITTER_${key}`, value]])),
    };
  }

  /** A clone of a new, empty repository at `url`, on branch `branch`. */
  async create(url: string, branch = 'main'): Promise<Worktree> {
    const path = url.replace(/^https:\/\//, '');
    await this.git(this.root, 'init', '--bare', '--initial-branch', branch, path);
    const worktree = new Worktree(this, join(this.root, 'worktrees', path));
    await this.git(this.root, 'clone', url, worktree.directory);
    await worktree.git('symbolic-ref', 'HEAD', `refs/heads/${branch}`);
    return worktree;
  }

  /** Runs `git` with `args` in `directory`, and returns its output. */
  async git(directory: string, ...args: string[]): Promise<string> {
    const child = new Process('git', args, { ...Process.baseEnv, ...this.env }, directory);
    const code = await child.exited;
    expect(code, `git ${args.join(' ')}: ${child.stderr}`).toBe(0);
    return child.stdout;
  }
}

/** A clone of a repository of a `GitHost`, where a guide's commands run. */
export class Worktree {
  constructor(readonly host: GitHost, readonly directory: string) {}

  /** Runs `git` with `args` in the worktree, and returns its output. */
  git(...args: string[]): Promise<string> {
    return this.host.git(this.directory, ...args);
  }

  /** Writes `files`, by path in the worktree. */
  async write(files: Record<string, string>) {
    for (const [path, content] of Object.entries(files)) {
      await mkdir(dirname(join(this.directory, path)), { recursive: true });
      await writeFile(join(this.directory, path), content);
    }
  }

  /** Commits `files` to `branch` and pushes it. A new branch starts from
   * branch `from`. */
  async push(branch: string, files: Record<string, string>, from?: string) {
    if (from) await this.git('switch', '--create', branch, from);
    else if ((await this.git('symbolic-ref', '--short', 'HEAD')).trim() !== branch) await this.git('switch', branch);
    await this.write(files);
    await this.git('add', '--all');
    await this.git('commit', '--message', `Update ${Object.keys(files).join(', ')}`);
    await this.git('push', 'origin', branch);
  }
}

/** The fixtures of the browser tests, with the page's clock under the
 * test's control, which `shoot` needs, and the page drawn as on a host. The
 * daemon reaches the repositories of `gitHost` at their URLs. */
export const test = base.extend<{ gitHost: GitHost }>({
  gitHost: async ({}, use) => {
    const root = await mkdtemp(join(tmpdir(), 'piqueld-git-'));
    try { await use(new GitHost(root)); } finally { await rm(root, { recursive: true, force: true }); }
  },
  processEnv: async ({ gitHost }, use) => { await use(gitHost.env); },
  page: async ({ page }, use) => {
    await page.clock.install();
    // Counts the dashboard's requests whose response hasn't fully arrived,
    // for `shoot` to wait for. Live streams use `EventSource`, so they don't
    // count.
    await page.addInitScript(() => {
      let loading = 0;
      const fetch = window.fetch;
      window.fetch = async (...args) => {
        loading++;
        try {
          const response = await fetch(...args);
          // Once the page has the whole body too, which it reads by itself.
          response.clone().arrayBuffer().finally(() => loading--).catch(() => {});
          return response;
        } catch (error) {
          loading--;
          throw error;
        }
      };
      // Whether no request is loading once the page ran the tasks already
      // queued, such as drawing a response that just arrived, or sending the
      // request it leads to.
      Object.assign(window, {
        settled: () => new Promise<boolean>(resolve => {
          const channel = new MessageChannel();
          channel.port1.onmessage = () => resolve(loading === 0);
          channel.port2.postMessage(null);
        }),
      });
    });
    // The browser image has no system UI font: its fallback has no bold
    // face, which the dashboard doesn't synthesize. The stylesheet itself
    // sets one, so the dashboard's CSP still applies.
    await page.route(url => url.pathname.startsWith('/dashboard/') && url.pathname.endsWith('.css'), async route => {
      const response = await route.fetch();
      const body = `${await response.text()}\n:root { font-family: "Liberation Sans", sans-serif !important; }\n`;
      await route.fulfill({ response, body });
    });
    // The fixture runs no ingress gateway, so it has no message. Report it as
    // a daemon with the default configuration does.
    await rewrite(page, '/api/v1/system/readiness', data => {
      if (!data.ingress.enabled) data.ingress.message = 'Public and private traffic are off in Settings; the gateway is stopped';
    });
    // The fixture listens on a random port, which the Addresses card shows.
    await rewrite(page, '/api/v1/system/addresses', data => {
      data.public_url = 'http://localhost:7845';
    });
    // The sidebar and Overview show the running version, which each release
    // changes.
    await rewrite(page, '/api/v1/system/updates', data => {
      data.current = { number: '0.2.0' };
    });
    await rewrite(page, '/api/v1/system/status', data => {
      data.daemon_version = '0.2.0';
    });
    await use(page);
  },
});

/** Saves the page as docs/images/`name`.png, cut 12 pixels below the
 * bottom of `through`, or 800 pixels tall without it, once `freeze` has
 * made its content the same on every run. With `from`, the image starts 12
 * pixels above it, the page scrolled under the sidebar, instead of at the
 * top of the page.
 *
 * The image records a fingerprint of what the browser draws: each element's
 * content and computed style, not its pixels, which antialiasing varies
 * between runs. A page whose fingerprint matches its image's isn't shot
 * again, so a change the image can't show leaves it as it is. With
 * `--update-snapshots=none`, as in CI, a page that no longer matches fails
 * instead. */
export async function shoot(page: Page, name: string, through?: Locator, from?: Locator) {
  await save(page, `docs/images/${name}.png`, 1280, () => page.screenshot({ animations: 'disabled' }), through, from);
}

/** Saves `only`, a part of the page, for piqueld.dev, with 12 pixels around
 * it, twice: as apps/site/dashboard.png, in a window 912 pixels wide, and as
 * apps/site/dashboard-narrow.png, in one 340 wide, as on a phone. The page's
 * main region is then 680 and 340 pixels wide, about what the site draws
 * each image at: the narrow one at its real size, the other a little larger.
 * Both are saved the way `shoot` saves a page, but at three device pixels per
 * CSS pixel, so they stay sharp. */
export async function shootForSite(page: Page, only: Locator) {
  const size = page.viewportSize();
  if (!size) throw new Error('the page has no fixed window size to restore');
  for (const [name, width] of [['dashboard', 912], ['dashboard-narrow', 340]] as const) {
    // `save` measures `only` in the window it is given, so narrow it first.
    await page.setViewportSize({ ...size, width });
    await save(page, `apps/site/${name}.png`, width, async () => {
      const box = await only.boundingBox();
      if (!box) throw new Error('the part of the page to save for the site is hidden');
      const clip = { x: box.x - 12, y: box.y - 12, width: box.width + 24, height: box.height + 24, scale: 3 };
      const session = await page.context().newCDPSession(page);
      try {
        return Buffer.from((await session.send('Page.captureScreenshot', { format: 'png', clip })).data, 'base64');
      } finally {
        await session.detach();
      }
    }, only);
  }
  await page.setViewportSize(size);
}

/** Saves what `take` draws of the page, in a window `width` pixels wide, as
 * `path`, a file of the repository, the way `shoot` describes. */
async function save(page: Page, path: string, width: number, take: () => Promise<Buffer>, through?: Locator, from?: Locator) {
  // Stop the dashboard's timers, without running any, so no refresh starts
  // while the page is measured and frozen. Fixing the time first makes
  // pausing at it skip nothing, however long the calls take.
  const now = Date.now();
  await page.clock.setFixedTime(now);
  await page.clock.pauseAt(now);
  // A page draws parts of itself, such as the sidebar's daemon status or an
  // environment's services, as their requests return, so a busy machine
  // would otherwise shoot it half drawn. Requests already under way still
  // finish with the clock paused.
  await expect.poll(() => page.evaluate(() => (window as unknown as { settled(): Promise<boolean> }).settled()),
    { message: 'the page is still loading' }).toBe(true);
  const top = await from?.evaluate(element => element.getBoundingClientRect().top + scrollY - 12) ?? 0;
  const bottom = await through?.evaluate(element => element.getBoundingClientRect().bottom + scrollY + 12);
  await page.setViewportSize({ width, height: bottom ? Math.ceil(bottom - top) : 800 });
  await page.evaluate(top => scrollTo(0, top), top);
  // What moved under the mouse would be highlighted or not, depending on when
  // the browser notices.
  await page.mouse.move(0, 0);
  const frozen = await freeze(page);
  const file = new URL(path, repository);
  const drawn = await fingerprint(page);
  const current = createHash('sha256').update(drawn).digest('hex');
  if (await readFile(file).then(Png.fingerprint, () => undefined) !== current) {
    if (test.info().config.updateSnapshots === 'none') {
      // What the page drew, to compare with a run that regenerates the image.
      await test.info().attach(`${path} fingerprint`, { body: drawn, contentType: 'text/plain' });
      throw new Error(`${path} shows an older version of its page: run just docs-screenshots`);
    }
    await writeFile(file, Png.withFingerprint(await take(), current));
  }
  // A live stream's message, which no clock delays, redraws it anyway.
  expect(frozen, 'a refresh redrew the page while it was saved').toEqual(expect.arrayContaining(await varying(page)));
  // Catch up with the time spent paused, so later pages read the daemon's
  // new timestamps as just now.
  await page.clock.setSystemTime(Date.now());
  await page.clock.resume();
}

/** Steadies the deployment pages the specs show, whose steps the fake engine
 * runs in a few milliseconds, never the same number: each step lasts as long
 * as `durations` gives for its phase, `[took, usually]`, else 500 ms, and
 * a rollout's tasks change state evenly over it, and the live events are
 * recorded a second apart from a fixed time. Docker names keep a fixed hash. */
export async function steadyDeployment(page: Page, durations: Record<string, [number, number]> = {}) {
  const named = (name?: string | null) => name?.replace(/-[0-9a-f]{12}$/, '-0123456789ab');
  // A stream the browser only connects to again long after its one message.
  const stream = (kind: string, items: unknown[]) =>
    ({ contentType: 'text/event-stream', body: `retry: 600000\n\n${items.map(item => `event: ${kind}\ndata: ${JSON.stringify(item)}\n\n`).join('')}` });
  await page.route(url => url.pathname.endsWith('/timeline/stream'), async (route: Route) => {
    const url = route.request().url().replace(/\/stream$/, '');
    const timeline = (await (await route.fetch({ url })).json()).data;
    let at = timeline.operation.started_at_ms;
    for (const step of timeline.steps) {
      const [took, usual] = durations[step.phase] ?? [500, 500];
      Object.assign(step, { resource: named(step.resource), started_at_ms: at, finished_at_ms: at + took, expected_ms: usual });
      // A rollout's tasks move through their states evenly over the step.
      for (const task of step.tasks ?? []) {
        task.spans.forEach((span: { from_ms: number }, index: number) => { span.from_ms = at + Math.round(took * index / task.spans.length); });
      }
      at += took;
    }
    timeline.operation.finished_at_ms = at;
    await route.fulfill(stream('timeline', [timeline]));
  });
  await page.route(url => url.pathname === '/api/v1/events/stream', async (route: Route) => {
    const operation = new URL(route.request().url()).searchParams.get('operation_id');
    const url = new URL(`/api/v1/events?operation_id=${operation}&limit=100`, route.request().url()).toString();
    const events = (await (await route.fetch({ url })).json()).data.items;
    // An instant, not the runner's local time, so every machine draws the
    // same clock in the browser.
    const start = Date.parse('2026-10-24T09:41:07Z');
    events.forEach((event: Record<string, any>, index: number) =>
      Object.assign(event, { created_at_ms: start + index * 1_000, resource: named(event.resource), message: named(event.message) }));
    await route.fulfill(stream('event', events));
  });
}

// The text that differs on every run: random IDs, UUIDs and digests, and
// dates, with their time or, as for dates more than a week away, without.
const identifier = String.raw`\b(?:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|[0-9a-f]{32,64})\b`;
const date = String.raw`\b\d{1,2}\/\d{1,2}\/\d{4}\b(?:, \d{1,2}:\d{2}:\d{2} [AP]M\b)?`;
const fixedDate = '10/24/2026, 9:41:07 AM';
const isoDate = String.raw`\b\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z\b`;

/** Each distinct ID, digest and date the page shows. */
async function varying(page: Page): Promise<string[]> {
  return page.evaluate(pattern => [...new Set(document.body.innerText.match(new RegExp(pattern, 'g')))], `${identifier}|${date}`);
}

/** What the frozen page draws, for `shoot` to hash: the window's size, then
 * each element with its text, form value, attributes, scroll position and
 * computed style. Leaves out what never draws: an HTML element that is
 * `display: none`, the attributes only scripts, links and screen readers
 * use, and the rules no element matches. Of what is outside the image, keeps
 * the place and size, which move what shows, and keeps all of what another
 * element covers. Stops the page's animations the way Playwright does for
 * the image. */
async function fingerprint(page: Page): Promise<string> {
  const drawn = await page.evaluate(() => {
    for (const animation of document.getAnimations()) {
      if (animation.effect?.getComputedTiming().endTime === Infinity) animation.cancel();
      else animation.finish();
    }
    // What no computed style below tells: animations, fonts, and the
    // browser's own parts of a form field.
    const rules = (list: CSSRuleList): string[] => Array.from(list).flatMap(rule =>
      rule instanceof CSSGroupingRule
        ? rules(rule.cssRules).map(text => `${rule instanceof CSSConditionRule ? rule.conditionText : ''} ${text}`)
        : /^@|::(?!before|after|marker|placeholder|backdrop)/.test(rule.cssText) ? rule.cssText : []);
    // Above or below the image, further than a shadow reaches.
    const apart = (element: Element) => {
      const { top, bottom } = element.getBoundingClientRect();
      return bottom < -100 || top > innerHeight + 100;
    };
    const draw = (element: Element): string => {
      if (element instanceof HTMLElement && getComputedStyle(element).display === 'none') return '';
      // A table's rows also set the width of the columns that show, and a
      // dialog can show far from the card it belongs to.
      if (element instanceof HTMLElement && !element.closest('table') && apart(element)
        && Array.from(element.querySelectorAll('*')).every(part => !part.getClientRects().length || apart(part))) {
        const { x, y, width, height } = element.getBoundingClientRect();
        return `<${[element.localName, ...[x, y, width, height].map(Math.round)].join(' ')}>\n`;
      }
      const style: string[] = [];
      // As specified, not as laid out, which the age of an event changes.
      element.computedStyleMap().forEach((values, name) => { if (!name.startsWith('--')) style.push(`${name}:${values.join()}`); });
      const parts = ['::before', '::after'].filter(part => !['none', 'normal'].includes(getComputedStyle(element, part).content));
      if (getComputedStyle(element).display.includes('list-item')) parts.push('::marker');
      if (element.matches(':placeholder-shown')) parts.push('::placeholder');
      if (element.matches(':modal')) parts.push('::backdrop');
      for (const part of parts) {
        const computed = getComputedStyle(element, part);
        style.push(part, ...Array.from(computed).filter(name => !name.startsWith('--')).map(name => `${name}:${computed.getPropertyValue(name)}`));
      }
      const attributes = Array.from(element.attributes, ({ name, value }) => `${name}=${value}`)
        .filter(attribute => !/^(?:class|style|id|for|name|href|title|role|value|aria-[\w-]+|data-[\w-]+)=/.test(attribute)).sort();
      // Which option is selected shows, but not its value.
      const { value, checked, selected } = element as HTMLInputElement & HTMLOptionElement;
      const scrolled = element.scrollLeft || element.scrollTop ? [`+${Math.round(element.scrollLeft)}+${Math.round(element.scrollTop)}`] : [];
      const children = Array.from(element.childNodes, node => node instanceof Element ? draw(node) : node instanceof Text ? node.data : '');
      return `<${[element.localName, ...attributes, element.matches('select, option') ? selected : value, checked, ...scrolled].join(' ')}>\n${style.join(';')}\n${children.join('')}\n`;
    };
    return [`${innerWidth}x${innerHeight}`, ...Array.from(document.styleSheets).flatMap(sheet => rules(sheet.cssRules)), draw(document.documentElement)].join('\n');
  });
  return drawn
    .replace(new RegExp(`${date}|${isoDate}`, 'g'), 'date')
    // Passkey credential IDs, as audit records name them: the browser's
    // authenticator draws them at random on every run.
    .replace(/passkey "[\w-]+"/g, 'passkey "id"')
    // Ages such as "just now" or "2 min ago" grow with how long the spec
    // took to reach the page, which varies between machines.
    .replace(/\b(?:just now|in a moment|in \d+ (?:min|h|d)|\d+ (?:min|h|d) ago)\b/g, 'age');
}

/** The fingerprint `shoot` records in a PNG, as a `tEXt` chunk. */
const Png = {
  keyword: 'piqueld:page',

  /** The fingerprint recorded in `png`, if any. */
  fingerprint(png: Buffer): string | undefined {
    for (let at = 8; at < png.length; at += 12 + png.readUInt32BE(at)) {
      if (png.toString('latin1', at + 4, at + 8) !== 'tEXt') continue;
      const [keyword, text] = png.toString('latin1', at + 8, at + 8 + png.readUInt32BE(at)).split('\0');
      if (keyword === Png.keyword) return text;
    }
  },

  /** `png` with `fingerprint` recorded before its last chunk, `IEND`. */
  withFingerprint(png: Buffer, fingerprint: string): Buffer {
    const data = Buffer.from(`tEXt${Png.keyword}\0${fingerprint}`, 'latin1');
    const length = Buffer.alloc(4);
    length.writeUInt32BE(data.length - 4);
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(crc32(data));
    const end = png.length - 12;
    return Buffer.concat([png.subarray(0, end), length, data, crc, png.subarray(end)]);
  },
};

/** Replaces the text that differs on every run: each random ID or digest by
 * one derived from its order on the page, and moves every date by the same
 * amount, the earliest to a fixed one, so the time between them still shows.
 * Returns the replacements. */
async function freeze(page: Page): Promise<string[]> {
  const identifiers = (await varying(page)).filter(value => new RegExp(`^${identifier}$`).test(value));
  const stable = Object.fromEntries(identifiers.map((value, index) => {
    const digest = createHash('sha256').update(`piqueld ${index}`).digest('hex');
    let at = 0;
    return [value, value.replace(/[0-9a-f]/g, () => digest[at++])];
  }));
  // Dates are parsed and formatted in the page, in its time zone and locale,
  // as the dashboard formats them: with their time or, as for dates more than
  // a week away, without.
  const dates = await page.evaluate(({ pattern, stable, date, fixedDate }) => {
    const dates = document.body.innerText.match(new RegExp(date, 'g')) ?? [];
    const shift = Date.parse(fixedDate) - Math.min(...dates.map(value => Date.parse(value)));
    const moved = (value: string) => {
      const at = new Date(Date.parse(value) + shift);
      return value.includes(',') ? at.toLocaleString() : at.toLocaleDateString();
    };
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      node.nodeValue = node.nodeValue!.replace(new RegExp(pattern, 'g'), (value, id?: string) => id ? stable[id] ?? id : moved(value));
    }
    return dates.map(moved);
  }, { pattern: `(${identifier})|${date}`, stable, date, fixedDate });
  return [...Object.values(stable), ...dates];
}

/** The tailnet address the onboarding screenshots show piqueld joining. */
const TAILNET_ORIGIN = 'https://piqueld.tail1234.ts.net';

/** The dashboard address the onboarding screenshots show for the daemon's
 * own, which a random port would otherwise change on every run. */
const LOCALHOST = 'http://localhost:7845';

/** Answers `route` with the daemon's response, its `origin` shown as
 * LOCALHOST and its port as LOCALHOST's, after `edit` changes its data. */
async function asLocalhost(route: Route, origin: string, edit: (data: any) => void = () => {}) {
  const response = await route.fetch();
  const port = new RegExp(`\\b${new URL(origin).port}\\b`, 'g');
  const json = JSON.parse((await response.text()).replaceAll(origin, LOCALHOST).replace(port, new URL(LOCALHOST).port));
  edit(json.data);
  await route.fulfill({ response, json });
}

/** A plan toward the tailnet node named piqueld: `node` and `address`
 * steps, then the browser access and account steps waiting for them. */
function tailnetPlan(node: object, address: object = {
  id: 'address', state: 'pending', message: "Waits for the tailnet node's address.", automatic: false,
}) {
  return {
    goal: { kind: 'tailscale', hostname: 'piqueld' },
    url: LOCALHOST,
    restarting: false,
    steps: [
      { automatic: false, ...node },
      address,
      { id: 'access', state: 'pending', message: "Waits for the dashboard's new address.", automatic: false },
      { id: 'account', state: 'pending', message: "Open the setup link at the dashboard's address.", automatic: false },
    ],
  };
}

/** Shoots onboarding of setup `link` before the account, as
 * docs/images/getting-started/onboarding-*.png: choosing the address, the
 * tailnet node before connecting and waiting for its login, the restart that
 * moves the dashboard there, and a domain waiting for its DNS provider. The
 * tailnet plans and the restart are mocked; the domain's plan is the
 * daemon's, and nothing is saved. */
export async function onboardingSteps(page: Page, link: string) {
  const origin = new URL(link).origin;
  let plan: object | null = null;
  let tailnet: object | null = null;
  const status = (route: Route) => asLocalhost(route, origin, data => {
    if (tailnet) data.tailnet = { ...data.tailnet, ...tailnet };
  });
  const plans = (route: Route) => plan ? route.fulfill({ json: { data: plan } }) : asLocalhost(route, origin);
  const advance = (route: Route) => route.fulfill({ json: { data: {
    applied: 'address',
    address: { url: TAILNET_ORIGIN, onboarding_url: `${TAILNET_ORIGIN}/dashboard/auth#invite=rotated`, setup_id: 'restarted' },
    plan,
  } } });
  const unreachable = (route: Route) => route.abort('connectionrefused');
  const card = page.locator('.onboarding-card');
  await page.route(/\/api\/v1\/setup(\/session)?$/, status);
  await page.route('**/api/v1/setup/plan', plans);
  await page.route('**/api/v1/setup/advance', advance);
  await page.route(`${TAILNET_ORIGIN}/health`, unreachable);
  try {
    await page.goto(link);
    await page.getByRole('radio', { name: /Your tailnet/ }).check();
    await expect(page.getByLabel('Node name', { exact: true })).toHaveValue('piqueld');
    await shoot(page, 'getting-started/onboarding-address', card);

    plan = tailnetPlan({
      id: 'tailnet_node', state: 'pending', automatic: true, message: 'No tailnet node is connected.',
      next_step: 'Setup connects a dedicated node named piqueld, which a person then approves on the tailnet.',
    });
    await page.getByRole('button', { name: 'Continue', exact: true }).click();
    await expect(page.getByRole('button', { name: 'Connect Tailscale', exact: true })).toBeVisible();
    await shoot(page, 'getting-started/onboarding-tailscale', card);

    plan = tailnetPlan({
      id: 'tailnet_node', state: 'pending', message: 'piqueld waits for a person to approve it on the tailnet.',
      next_step: 'Open the login URL and approve the device.', url: 'https://login.tailscale.com/a/1a2b3c4d5e',
    });
    await page.reload();
    await expect(page.getByRole('link', { name: 'Approve in Tailscale', exact: true })).toBeVisible();
    await shoot(page, 'getting-started/onboarding-tailscale-login', card);

    tailnet = {
      enabled: true, source: 'changed', hostname: 'piqueld', healthy: true, state: 'Running',
      login_url: null, dns_name: 'piqueld.tail1234.ts.net.', url: TAILNET_ORIGIN, message: 'Connected.',
    };
    plan = tailnetPlan(
      { id: 'tailnet_node', state: 'ready', message: `piqueld.tail1234.ts.net is logged in and serves ${TAILNET_ORIGIN}.` },
      {
        id: 'address', state: 'pending', automatic: true, message: `The dashboard is at ${LOCALHOST}.`,
        next_step: "Setup moves it to the tailnet node's address, rotates the setup link and restarts piqueld.",
      },
    );
    await page.reload();
    await page.getByRole('button', { name: 'Move the dashboard', exact: true }).click();
    await expect(page.getByRole('heading', { name: 'Restarting…', exact: true })).toBeVisible();
    await shoot(page, 'getting-started/onboarding-restarting', card);

    plan = null;
    tailnet = null;
    await page.reload();
    await page.getByRole('radio', { name: /Your own domain/ }).check();
    await page.getByLabel('Dashboard hostname', { exact: true }).fill('dashboard.example.com');
    await page.getByRole('button', { name: 'Continue', exact: true }).click();
    await expect(page.getByRole('heading', { name: 'Add a DNS provider', exact: true })).toBeVisible();
    await shoot(page, 'getting-started/onboarding-domain', card);
    await page.getByRole('button', { name: 'Choose another address', exact: true }).click();
    await page.goto('about:blank');
  } finally {
    await page.unroute(/\/api\/v1\/setup(\/session)?$/, status);
    await page.unroute('**/api/v1/setup/plan', plans);
    await page.unroute('**/api/v1/setup/advance', advance);
    await page.unroute(`${TAILNET_ORIGIN}/health`, unreachable);
  }
}

/** The "Create your account" page of setup `link`, filled in for alice,
 * with the daemon's address shown as LOCALHOST. */
export async function accountForm(page: Page, link: string) {
  const origin = new URL(link).origin;
  const fixedOrigin = (route: Route) => asLocalhost(route, origin);
  await page.route(/\/api\/v1\/setup(\/session|\/plan)?$/, fixedOrigin);
  try {
    await fillRegistration(page, link, 'alice', { display: 'Alice', passkey: 'Laptop' });
  } finally {
    await page.unroute(/\/api\/v1\/setup(\/session|\/plan)?$/, fixedOrigin);
  }
}

/** The `index`th TOML block of `guide`, a page under docs/, after its
 * heading `section` when given. */
export async function manifest(guide: string, section?: string, index = 0): Promise<string> {
  let markdown = await readFile(new URL(guide, docs), 'utf8');
  if (section) {
    const heading = markdown.search(new RegExp(`^#+ ${section}$`, 'm'));
    if (heading < 0) throw new Error(`${guide} has no section ${section}`);
    markdown = markdown.slice(heading);
  }
  const block = [...markdown.matchAll(/^( *)```toml\n([\s\S]*?)^\1```/gm)][index];
  if (!block) throw new Error(`${guide} shows no TOML block ${index} after ${section ?? 'its start'}`);
  const [, indent, toml] = block;
  return toml.replace(new RegExp(`^${indent}`, 'gm'), '');
}

/** `piquelctl`, signed in with a token of the page's account, running the
 * commands of a guide. */
export class Piquelctl {
  private constructor(readonly cli: Cli, readonly token: string) {}

  static async signIn(page: Page, cli: Cli): Promise<Piquelctl> {
    // Creating a token needs a recent passkey sign-in, which a setup
    // link's session isn't.
    await confirmPasskey(page);
    return new Piquelctl(cli, await adminToken(page, 'Screenshots'));
  }

  /** Runs `piquelctl` with `args`, in directory `cwd` and with `input` as
   * its standard input when given, and returns its output. */
  async run(args: string[], cwd?: string, input?: string): Promise<string> {
    const result = await this.cli.run(args, this.token, cwd, input);
    expect(result.code, `piquelctl ${args.join(' ')}: ${result.stderr}`).toBe(0);
    return result.stdout;
  }

  /** Runs the first `piquelctl <command> …` line of `guide`, a page under
   * docs/, as the guide does, without its confirmation prompt. */
  async runFrom(guide: string, command: string) {
    const line = (await readFile(new URL(guide, docs), 'utf8')).split('\n').map(line => line.trim())
      .find(line => line.startsWith(`piquelctl ${command} `));
    if (!line) throw new Error(`${guide} shows no piquelctl ${command} command`);
    await this.run([...line.split(/\s+/).slice(1), '--yes']);
  }

  /** Writes `content` to file `name` for a command to read, and returns
   * its path. */
  async write(name: string, content: string): Promise<string> {
    const file = join(this.cli.daemon.directory, name);
    await writeFile(file, content);
    return file;
  }

  /** Saves TOML `manifest` with `piquelctl app apply`, deploying it unless
   * `deploy` is false. */
  async apply(manifest: string, deploy = true) {
    await this.run(await this.applying(manifest, deploy));
  }

  /** Saves and deploys TOML `manifest`, whose deployment must fail. */
  async applyFailing(manifest: string) {
    const result = await this.cli.run(await this.applying(manifest, true), this.token);
    expect(result.code, `the deployment succeeded: ${result.stdout}`).not.toBe(0);
  }

  /** The arguments of `piquelctl app apply` saving `manifest`. */
  private async applying(manifest: string, deploy: boolean): Promise<string[]> {
    const file = await this.write('manifest.toml', manifest);
    return ['app', 'apply', '--file', file, '--yes', ...deploy ? ['--deploy'] : []];
  }
}

/** The Overview, once every application is healthy and the latest deployment succeeded. */
export async function overview(page: Page) {
  await page.goto('/dashboard/');
  const metric = (name: string) => page.locator('.metric', { hasText: name }).locator('strong').textContent();
  await expect.poll(async () => await metric('Healthy') === await metric('Applications')).toBe(true);
  // The dashboard refreshes every 15 seconds, so the deployment's end can
  // take a whole interval to show.
  await expect(page.getByRole('region', { name: 'Recent deployments' }).getByRole('row').nth(1)).toContainText(/succeeded/i, { timeout: 30_000 });
}

/** Application `name`'s page, reached as a reader would from a dashboard
 * loaded afresh, so its list of applications is current, on its tab `tab`
 * when given. */
export async function application(page: Page, name: string, tab?: string) {
  await page.goto('/dashboard/');
  await page.getByRole('navigation', { name: 'Dashboard navigation' }).getByRole('link', { name: 'Applications', exact: true }).click();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Applications');
  await page.getByRole('region', { name: 'Applications', exact: true }).getByRole('link').filter({ hasText: name }).click();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
  if (tab) await applicationTab(page, tab).click();
}

/** The "Create application" dialog, opened from Applications as a reader
 * would, with the application name `name` filled in. */
export async function newApplication(page: Page, name: string): Promise<Locator> {
  await page.goto('/dashboard/');
  await page.getByRole('navigation', { name: 'Dashboard navigation' }).getByRole('link', { name: 'Applications', exact: true }).click();
  await page.getByRole('button', { name: 'New application', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Create application' });
  await dialog.getByLabel('Application name', { exact: true }).fill(name);
  return dialog;
}

/** Creates application `name` in the dashboard, and opens it. */
export async function createApplication(page: Page, name: string) {
  await (await newApplication(page, name)).getByRole('button', { name: 'Create application', exact: true }).click();
  await expect(title(page)).toHaveText(name);
}

/** Selects the only visible "Save changes" button, of the settings group
 * being edited, and waits until it saved. */
export async function saveChanges(page: Page) {
  const save = page.getByRole('button', { name: 'Save changes', exact: true }).locator('visible=true');
  await save.click();
  await expect(save).toHaveCount(0);
}

/** Service `name` of application `app`, on its tab `tab`. */
export async function service(page: Page, app: string, name: string, tab: string) {
  await application(page, app, 'Services');
  await page.locator('a.list-row', { hasText: name }).click();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
  await serviceTab(page, tab).click();
}

/** Environment `name` of application `app`, reached as a reader would, once
 * its services converged. */
export async function environment(page: Page, app: string, name: string) {
  await openEnvironment(page, app, name);
  await expect(page.getByRole('region', { name: 'Observed services' })).toContainText(/converged/i);
  // The latest operation and the health in the title settle after the
  // deployment, the title with the dashboard's next refresh.
  await expect(card(page, 'Runtime status')).toContainText(/succeeded/i, { timeout: 30_000 });
  await expect(page.locator('.detail-title .badge')).toHaveText('Converged', { timeout: 30_000 });
}

/** Environment `name` of application `app`, reached as a reader would. */
async function openEnvironment(page: Page, app: string, name: string) {
  await application(page, app, 'Overview');
  await page.getByRole('main').getByRole('link').filter({ hasText: name }).click();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText(name);
}

/** The card granting environment `name` of application `app` the daemon's
 * telemetry, on the environment's Settings tab. */
export async function telemetryGrant(page: Page, app: string, name: string): Promise<Locator> {
  await openEnvironment(page, app, name);
  await environmentTab(page, 'Settings').click();
  const card = page.locator('section.card').filter({ has: page.getByRole('button', { name: 'Grant telemetry', exact: true }) });
  await expect(card).toContainText('Not granted');
  return card;
}

/** The Accounts page, once its accounts loaded. */
export async function accounts(page: Page) {
  await page.goto('/dashboard/accounts');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Accounts');
  await expect(accountRows(page).first()).toBeVisible();
}

/** Creates an invitation link on the Accounts page, as
 * docs/user/accounts/accounts.md does, and returns it. */
export async function invite(page: Page, preset: string, applications: string[] = []): Promise<string> {
  await page.getByRole('button', { name: 'Invite', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Create invitation' });
  await chooseGrants(dialog, preset, applications);
  await dialog.getByRole('button', { name: 'Create link', exact: true }).click();
  return done(page);
}

/** The Networking tab of application `app`, once its saved routes and the
 * ingress status are loaded. */
export async function routes(page: Page, app: string) {
  await application(page, app, 'Networking');
  await expect(card(page, 'Routes').getByRole('listitem').first()).toBeVisible();
  // The notice that the fixture's gateway is off shows once readiness loaded.
  await expect(card(page, 'Routes').getByRole('status')).toContainText('Public and private traffic are off');
}

/** The Errors page, once it lists `count` failures. */
export async function errors(page: Page, count: number) {
  await page.goto('/dashboard/errors');
  await expect(page.locator('article.event')).toHaveCount(count);
}

/** The Notifications page, once `count` deliveries were delivered. */
export async function notifications(page: Page, count: number) {
  await page.goto('/dashboard/notifications');
  await expect(deliveries(page).getByRole('row').filter({ hasText: 'Delivered' })).toHaveCount(count);
}

/** The form editing notification destination `name`. */
export async function destination(page: Page, name: string): Promise<Locator> {
  await page.goto('/dashboard/notifications');
  await page.getByRole('row').filter({ hasText: name }).getByRole('button', { name: 'Edit', exact: true }).click();
  const form = page.getByRole('dialog', { name: 'Notification destination' });
  await expect(form.getByLabel('Name', { exact: true })).toHaveValue(name);
  return form;
}

/** The Notifications page's Deliveries list. */
export const deliveries = (page: Page) => card(page, 'Deliveries');

/** The Audit page, once its chain was verified intact. */
export async function audit(page: Page) {
  await page.goto('/dashboard/audit');
  await page.getByRole('button', { name: 'Verify integrity', exact: true }).click();
  await expect(page.getByText(/^Intact:/)).toBeVisible();
}

/** The Agents page, once it lists `count` agents. */
export async function agents(page: Page, count: number) {
  await page.goto('/dashboard/agents');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Agents');
  await expect(page.getByRole('list', { name: 'Agents' }).getByRole('listitem')).toHaveCount(count);
}

/** Agent `name`'s page, on its `tab`, once its details or its audit trail
 * loaded. */
export async function agent(page: Page, name: string, tab: 'Access' | 'Activity') {
  await page.goto('/dashboard/agents');
  await page.getByRole('list', { name: 'Agents' }).getByRole('link', { name, exact: true }).click();
  await expect(page.getByRole('heading', { level: 1, name, exact: true })).toBeVisible();
  await page.getByRole('tablist', { name: 'Agent sections' }).getByRole('tab', { name: tab, exact: true }).click();
  const loaded = tab === 'Access' ? card(page, 'Details') : page.getByRole('region', { name: 'Activity' }).getByRole('table');
  await expect(loaded).toBeVisible();
}

/** The "New agent" manual token flow on its Access step, with `preset` on
 * `applications` chosen. */
export async function newAgent(page: Page, preset: string, applications: string[] = []): Promise<Locator> {
  await page.goto('/dashboard/agents');
  await page.getByRole('link', { name: 'New agent', exact: true }).click();
  await expect(page).toHaveURL(/\/dashboard\/agents\/new$/);
  await page.getByRole('button', { name: 'Create a token manually', exact: true }).click();
  const wizard = page.locator('.wizard-card');
  await chooseGrants(wizard, preset, applications);
  return wizard;
}

/** Creates agent `name` through the manual token flow and returns the token
 * shown once on its final step. */
export async function createAgent(page: Page, name: string, preset: string, applications: string[] = []): Promise<string> {
  const wizard = await newAgent(page, preset, applications);
  await wizard.getByRole('button', { name: 'Continue', exact: true }).click();
  await wizard.getByLabel('Agent name', { exact: true }).fill(name);
  await wizard.getByRole('button', { name: 'Create agent', exact: true }).click();
  await expect(wizard.getByRole('heading', { name: 'Agent token created' })).toBeVisible();
  const token = (await wizard.locator('.secret-box').first().innerText()).trim();
  await wizard.getByRole('button', { name: 'Done', exact: true }).click();
  await expect(page).toHaveURL(/\/dashboard\/agents$/);
  return token;
}
