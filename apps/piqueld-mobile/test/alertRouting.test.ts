import assert from "node:assert/strict";
import { test, type TestContext } from "node:test";
import { createElement, type ReactElement } from "react";

import {
  AppState,
  choose,
  mount,
  notification,
  profile,
  profiles,
  respond,
  screen,
  step,
} from "./native.ts";

const { default: RootLayout } = await import("../src/app/_layout.tsx");
const { DraftScreen, useDraft } = await import("../src/drafts.tsx");

async function launch(
  t: TestContext,
  cold: ReturnType<typeof notification> | null = null,
  content: ReactElement | null = null,
) {
  const target = profiles.add({
    origin: "https://other.test",
    account: profile.account,
    token: "other",
  });
  await profiles.changeAlerts(
    target,
    {
      allowed: () => Promise.resolve(true),
      device: () => Promise.resolve({ platform: "apns_sandbox", token: "test" }),
    },
    "allow",
  );
  profiles.select(profile);
  profiles.restore();
  screen.content = content;
  screen.routes.length = 0;
  screen.response = cold;
  screen.buttons = [];
  const view = await mount(createElement(RootLayout));
  t.after(async () => {
    await step(() => {
      AppState.change("background");
      view.unmount();
    });
    profiles.end(target, true);
  });
  return {
    target,
    tap: (identifier: string, key = "alert-key") =>
      step(() => {
        respond(notification(identifier, key));
      }),
    opened: () => {
      assert.equal(profiles.list()?.[0]?.id, target.id);
      assert.deepEqual(screen.routes, [
        "/profiles",
        { pathname: "/profiles/[profile]", params: { profile: target.id } },
      ]);
      assert.equal(screen.response, null);
    },
  };
}

function background() {
  return step(() => {
    AppState.change("background");
  });
}

function resume() {
  return step(() => {
    screen.unlock = Promise.withResolvers<undefined>();
    AppState.change("active");
  });
}

function unlock() {
  return step(() => {
    screen.unlock.resolve(undefined);
  });
}

function fellBack() {
  assert.deepEqual(screen.routes, ["/profiles"]);
  assert.equal(profiles.list()?.[0]?.id, profile.id);
  assert.equal(screen.response, null);
}

function stayed() {
  assert.deepEqual(screen.routes, []);
  assert.equal(profiles.list()?.[0]?.id, profile.id);
}

await test("a cold alert waits for unlock and opens its saved profile only once", async (t) => {
  const cold = notification("cold", "alert-key");
  const app = await launch(t, cold);
  await resume();
  stayed();
  assert.equal(screen.response, cold);
  await unlock();
  app.opened();
  await background();
  await resume();
  await unlock();
  app.opened();
  await app.tap("cold");
  app.opened();
});

await test("an unknown alert cannot select a profile by its local ID", async (t) => {
  const app = await launch(t);
  await resume();
  await unlock();
  await app.tap("unknown", app.target.id);
  fellBack();
});

for (const remove of [false, true]) {
  await test(`an alert for a profile ${remove ? "removed" : "signed out"} before unlock falls back to Profiles`, async (t) => {
    const app = await launch(t);
    await resume();
    await unlock();
    await background();
    await app.tap("stale");
    await resume();
    stayed();
    profiles.end(app.target, remove);
    profiles.restore();
    await unlock();
    fellBack();
  });
}

function Editor() {
  useDraft(true);
  return null;
}

await test("a background tap waits for unlock and consent to discard a draft", async (t) => {
  const app = await launch(
    t,
    null,
    createElement(DraftScreen, { children: createElement(Editor) }),
  );
  await resume();
  await unlock();
  await background();
  await app.tap("cancel");
  await resume();
  stayed();
  assert.deepEqual(screen.buttons, []);
  await unlock();
  stayed();
  await choose("Keep editing");
  stayed();
  assert.ok(screen.back !== undefined);
  screen.buttons = [];
  await app.tap("discard");
  stayed();
  await background();
  await choose("Discard");
  stayed();
  await resume();
  stayed();
  await unlock();
  app.opened();
});
