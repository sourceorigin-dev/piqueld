import type { TestContext } from "node:test";

import { Profiles } from "../src/profiles.ts";
import { Fixture, MemoryStorage } from "./fixture.ts";

export async function writer(t: TestContext, env: Record<string, string> = {}) {
  const fixture = await Fixture.start({ env });
  t.after(() => fixture.close());
  const writes: string[] = [];
  const profiles = new Profiles(new MemoryStorage(), (request, init) => {
    if (request.method !== "GET") writes.push(new URL(request.url).pathname);
    return fetch(request, init);
  });
  const profile = await fixture.signIn(profiles, "ada");
  return { fixture, profiles, profile, writes };
}
