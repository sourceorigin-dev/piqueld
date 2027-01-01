import assert from "node:assert/strict";
import { spawn, type ChildProcess } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { env as host } from "node:process";
import { settle, type Client } from "@piqueld/client";

import type { Profile, Profiles } from "../src/profiles.ts";
import { daemon } from "../src/session.ts";
import { SignIn, type SignInState } from "../src/signIn.ts";
import { Https } from "./https.ts";

const environment: Record<string, string | undefined> = host;
const root = resolve(import.meta.dirname, "../../..");
const target = resolve(root, environment.CARGO_TARGET_DIR ?? "target");
type Account = "ada" | "ben";

interface Options {
  name?: string;
  backend?: "fake" | "stub";
  version?: "current" | "0.3.0";
  env?: Record<string, string>;
}

export class MemoryStorage extends Map<string, string> {
  getItem(key: string) {
    return this.get(key) ?? null;
  }

  setItem(key: string, value: string) {
    this.set(key, value);
  }
}

/** Wait for an observable sign-in transition, failing immediately on a terminal error. */
export async function waitForStep<S extends SignInState["step"]>(
  attempt: SignIn,
  step: S,
): Promise<Extract<SignInState, { step: S }>> {
  const ready = Promise.withResolvers<Extract<SignInState, { step: S }>>();
  function matches(state: SignInState): state is Extract<SignInState, { step: S }> {
    return state.step === step;
  }
  function check() {
    const state = attempt.state;
    if (matches(state)) ready.resolve(state);
    else if (state.step === "ended" || state.step === "signed_in") {
      const problem = state.step === "ended" ? JSON.stringify(state.ended) : state.step;
      ready.reject(new Error(`Expected ${step}, got ${problem}`));
    }
  }
  const unsubscribe = attempt.subscribe(check);
  const timeout = setTimeout(() => {
    ready.reject(new Error(`Timed out waiting for ${step}`));
  }, 30000);
  try {
    check();
    return await ready.promise;
  } finally {
    clearTimeout(timeout);
    unsubscribe();
  }
}

/** One isolated store and daemon, with a stable HTTPS address across restarts. */
export class Fixture extends Https {
  readonly directory: string;
  readonly caFile: string;
  readonly #options: Options;
  readonly #tokens = {
    ada: randomBytes(32).toString("base64url"),
    ben: randomBytes(32).toString("base64url"),
  };
  #child?: ChildProcess;

  private constructor(directory: string, options: Options) {
    super();
    this.directory = directory;
    this.caFile = join(directory, "ca.pem");
    this.#options = options;
  }

  static async start(options: Options = {}): Promise<Fixture> {
    const fixture = new Fixture(await mkdtemp("/tmp/piqueld-mobile-"), options);
    try {
      await fixture.listen(fixture.directory);
      await fixture.#launch(true);
      return fixture;
    } catch (error) {
      await fixture.close();
      throw error;
    }
  }

  async #launch(seed: boolean) {
    const { name = "alpha", backend, env, version } = this.#options;
    const binary =
      version === "0.3.0"
        ? "mobile-0.3.0/debug/examples/mobile_legacy"
        : "debug/examples/browser_fixture";
    const child = spawn(join(target, binary), [], {
      cwd: this.directory,
      env: {
        ...env,
        PATH: environment.PATH,
        NODE_ENV: "test",
        HOME: this.directory,
        GIT_CONFIG_NOSYSTEM: "1",
        TOKIO_WORKER_THREADS: "2",
        PIQUELD_PLAYWRIGHT_DATA_DIR: this.directory,
        PIQUELD_PLAYWRIGHT_FAKE_DOCKER: backend === "stub" ? "0" : "1",
        PIQUELD_MOBILE_PORT: String(this.port),
        PIQUELD_MOBILE_SEED: seed ? name : undefined,
        MOBILE_ADMIN_HASH: createHash("sha256").update(this.#tokens.ada).digest("base64url"),
        MOBILE_READER_HASH: createHash("sha256").update(this.#tokens.ben).digest("base64url"),
      },
      stdio: ["pipe", "pipe", "inherit"],
    });
    this.#child = child;
    const output = createInterface({ input: child.stdout });
    const abort = AbortSignal.timeout(30000);
    try {
      const line = once(output, "line", { signal: abort });
      const result: unknown[] = await Promise.race([line, once(child, "close", { signal: abort })]);
      const value = result[0];
      assert.equal(typeof value, "string", `${binary} stopped before readiness`);
      const ready: unknown = JSON.parse(String(value));
      assert.ok(
        ready !== null &&
          typeof ready === "object" &&
          "port" in ready &&
          typeof ready.port === "number" &&
          "origin" in ready,
      );
      assert.equal(ready.origin, this.origin);
      this.upstream = ready.port;
      this.connect();
    } finally {
      output.close();
    }
  }

  get admin(): Client {
    return daemon(this.origin, fetch, this.#tokens.ada);
  }

  async approve(link: string, account: Account) {
    const url = new URL(link);
    assert.equal(url.origin, this.origin);
    assert.equal(url.pathname, "/dashboard/auth");
    const code = new URLSearchParams(url.hash.slice(1)).get("device");
    assert.ok(code !== null);
    const client = daemon(this.origin, fetch, this.#tokens[account]);
    const decision = await settle(
      client.POST("/api/v1/auth/device/approve", { body: { user_code: code } }),
    );
    if (!decision.ok) throw new Error(`Approval failed: ${JSON.stringify(decision.failure)}`);
  }

  async signIn(profiles: Profiles, account: Account): Promise<Profile> {
    const attempt = SignIn.begin(this.origin, (login) => profiles.add(login));
    try {
      const { link } = await waitForStep(attempt, "waiting");
      await this.approve(link, account);
      const { profile } = await waitForStep(attempt, "signed_in");
      assert.deepEqual(profile.account, { id: account, username: account });
      assert.equal(profile.origin, this.origin);
      return profile;
    } finally {
      if (SignIn.current === attempt) await attempt.cancel();
    }
  }

  async #stop() {
    const child = this.#child;
    if (child?.pid === undefined || child.exitCode !== null || child.signalCode !== null) return;
    const exited = once(child, "close");
    child.stdin?.end();
    const timer = setTimeout(() => child.kill("SIGKILL"), 5000);
    try {
      await exited;
    } finally {
      clearTimeout(timer);
    }
  }

  async restart() {
    this.disconnect();
    await this.#stop();
    await rm(join(this.directory, "api.sock"), { force: true });
    await this.#launch(false);
  }

  async close() {
    try {
      await Promise.all([this.shutdown(), this.#stop()]);
    } finally {
      await rm(this.directory, { recursive: true, force: true });
    }
  }
}
