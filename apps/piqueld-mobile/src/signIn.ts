/**
 * Signing in to a daemon's dashboard through device approval: the daemon's
 * approval page, opened in the system authentication browser, asks for the
 * passkey on the dashboard's own origin, and the app collects the session by
 * polling the daemon it started with. Nothing the browser hands back is read.
 */

import {
  createClient,
  settle,
  type Client,
  type ClientOptions,
  type Failure,
  type Result,
  type Schemas,
} from "@piqueld/client";

import type { Profile } from "./profiles.ts";

/** Why a sign-in ended without a session. */
export type Ended =
  /** Someone denied the request on the approval page. */
  | { kind: "denied" }
  /** Nobody approved the request before it expired. */
  | { kind: "expired" }
  /** The person stopped the sign-in in the app. */
  | { kind: "cancelled" }
  /** Anything else, explained by `message`. */
  | { kind: "failed"; message: string };

/** Where a sign-in stands. */
export type SignInState =
  /** Checking the dashboard's address and asking the daemon for a request. */
  | { step: "checking" }
  /**
   * Waiting for the request to be approved on `link`, the approval page with
   * `userCode` filled in. `unreachable` while the last poll failed to reach
   * the daemon; polling continues until `expiresAt`, in Unix milliseconds.
   */
  | {
      step: "waiting";
      userCode: string;
      link: string;
      requester: string | undefined;
      expiresAt: number;
      unreachable: boolean;
    }
  /** Approved: reading the daemon with the new session to check it works. */
  | { step: "verifying" }
  /** Signed in, with what the session read. */
  | { step: "signed_in"; profile: Profile }
  | { step: "ended"; ended: Ended };

/** What the app shows for a request that failed to reach the daemon or was refused. */
function describe(failure: Failure): string {
  switch (failure.kind) {
    case "denied":
    case "api":
      return failure.error.message;
    case "not_ready":
      return "The daemon isn't ready yet. Try again in a moment.";
    case "invalid_response":
      return `Something other than piqueld answered with status ${String(failure.status)}. Check the address.`;
    case "cancelled":
      return "The request was cancelled.";
    case "transport":
      return "Can't reach this address. Check that Tailscale is connected and the address is right.";
  }
}

/**
 * One sign-in to the daemon at `origin`: from checking the address to a
 * verified session. Create it with `SignIn.begin`, follow `state` through
 * `subscribe`, open `link` while `waiting`, and call `wake` whenever the app
 * may have missed a poll, such as on returning to the foreground.
 */
export class SignIn {
  /** The sign-in in progress, which `piqueld-mobile://auth/return` wakes. */
  static current: SignIn | undefined;

  /** The dashboard's origin, which every request of the sign-in goes to. */
  readonly origin: string;
  readonly #fetch: ClientOptions["fetch"];
  readonly #client: Client;
  readonly #abort = new AbortController();
  readonly #listeners = new Set<() => void>();
  #state: SignInState = { step: "checking" };
  #deviceCode: string | undefined;
  /** Milliseconds between polls, the daemon's interval plus any `slow_down`. */
  #interval = 5_000;
  /** When the next poll is due, in Unix milliseconds. */
  #nextAt = 0;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #polling = false;

  private constructor(origin: string, fetch: ClientOptions["fetch"]) {
    this.origin = origin;
    this.#fetch = fetch;
    this.#client = createClient({ baseUrl: origin, ...(fetch === undefined ? {} : { fetch }) });
  }

  /**
   * The origin of the dashboard at `address`, such as
   * `https://piqueld.example.ts.net:8443`, or why it can't be one. A missing
   * scheme means `https`; any path is dropped.
   */
  static origin(address: string): { ok: true; origin: string } | { ok: false; problem: string } {
    const trimmed = address.trim();
    if (trimmed === "") return { ok: false, problem: "Enter the dashboard's address." };
    let url: URL;
    try {
      url = new URL(/^[a-z][a-z0-9+.-]*:\/\//i.test(trimmed) ? trimmed : `https://${trimmed}`);
    } catch {
      return { ok: false, problem: "This isn't a web address." };
    }
    if (url.protocol !== "https:") {
      return { ok: false, problem: "The dashboard's address must start with https://." };
    }
    if (url.username !== "" || url.password !== "") {
      return { ok: false, problem: "Leave the user name and password out of the address." };
    }
    return { ok: true, origin: url.origin };
  }

  /**
   * Starts signing in to the dashboard at `origin`, from `SignIn.origin`,
   * cancelling any sign-in already in progress. `fetch` sends its requests;
   * the global `fetch` by default.
   */
  static begin(origin: string, fetch?: ClientOptions["fetch"]): SignIn {
    void SignIn.current?.cancel();
    const signIn = new SignIn(origin, fetch);
    SignIn.current = signIn;
    void signIn.#start();
    return signIn;
  }

  /** Where the sign-in stands. */
  get state(): SignInState {
    return this.#state;
  }

  /** Calls `listener` on every change of `state`; returns what stops it. */
  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  };

  /**
   * Polls as soon as the daemon allows, if it is due: the browser returned,
   * or the app came back to the foreground. Calling it again, or once the
   * sign-in ended, does nothing more.
   */
  wake(): void {
    if (this.#state.step === "waiting" && !this.#polling) this.#schedule(this.#nextAt);
  }

  /**
   * Stops the sign-in, unless it already ended, and asks the daemon to
   * cancel the request. An approval the app hasn't collected issues nothing;
   * a session a poll already in flight collects is signed out.
   */
  async cancel(): Promise<void> {
    if (this.#state.step === "signed_in" || this.#state.step === "ended") return;
    const collecting = this.#state.step === "verifying";
    this.#abort.abort();
    this.#end({ kind: "cancelled" });
    if (!collecting) await this.#cancelRequest();
  }

  /** Asks the daemon to cancel the request, if there is one, ignoring the answer. */
  async #cancelRequest(): Promise<void> {
    const deviceCode = this.#deviceCode;
    if (deviceCode === undefined) return;
    await settle(
      this.#client.POST("/api/v1/auth/device/cancel", { body: { device_code: deviceCode } }),
    );
  }

  /** Whether `cancel` stopped the sign-in. */
  #cancelled(): boolean {
    return this.#abort.signal.aborted;
  }

  /** Moves to `state`, which stops waking this sign-in once it has ended. */
  #set(state: SignInState): void {
    this.#state = state;
    if ((state.step === "signed_in" || state.step === "ended") && SignIn.current === this) {
      SignIn.current = undefined;
    }
    for (const listener of this.#listeners) listener();
  }

  #end(ended: Ended): void {
    clearTimeout(this.#timer);
    this.#set({ step: "ended", ended });
  }

  #fail(message: string): void {
    this.#end({ kind: "failed", message });
  }

  /** Checks the address names this daemon's dashboard, then starts a mobile device request. */
  async #start(): Promise<void> {
    const { signal } = this.#abort;
    const status = await settle(this.#client.GET("/api/v1/auth/status", { signal }));
    if (this.#cancelled()) return;
    if (!status.ok) {
      this.#fail(describe(status.failure));
      return;
    }
    const dashboard = SignIn.origin(status.data.public_url);
    if (!dashboard.ok || dashboard.origin !== this.origin) {
      this.#fail(
        `This daemon's dashboard is at ${status.data.public_url}. Enter that address instead.`,
      );
      return;
    }
    if (!status.data.initialized) {
      this.#fail(
        "This daemon has no account yet. Create the first one on the daemon host, then sign in.",
      );
      return;
    }
    const started = await settle(
      this.#client.POST("/api/v1/auth/device/start", { body: { client: "mobile" }, signal }),
    );
    if (!started.ok) {
      if (!this.#cancelled()) this.#fail(describe(started.failure));
      return;
    }
    const start = started.data;
    this.#deviceCode = start.device_code;
    if (this.#cancelled()) return this.#cancelRequest();
    if (start.client !== "mobile") {
      this.#fail("This daemon is too old to sign in the app. Update piqueld, then try again.");
      return this.#cancelRequest();
    }
    const link = start.verification_uri_complete ?? undefined;
    if (link === undefined || !URL.canParse(link) || new URL(link).origin !== this.origin) {
      this.#fail("The daemon's approval page isn't on this dashboard's address.");
      return this.#cancelRequest();
    }
    this.#interval = Math.max(start.interval, 1) * 1_000;
    const now = Date.now();
    this.#set({
      step: "waiting",
      userCode: start.user_code,
      link,
      requester: start.requester ?? undefined,
      expiresAt: now + start.expires_in * 1_000,
      unreachable: false,
    });
    this.#schedule(now + this.#interval);
  }

  /** Polls at `at`, in Unix milliseconds, or at expiry if that comes first. */
  #schedule(at: number): void {
    if (this.#state.step !== "waiting") return;
    clearTimeout(this.#timer);
    this.#nextAt = at;
    const due = Math.min(at, this.#state.expiresAt);
    this.#timer = setTimeout(() => void this.#poll(), Math.max(0, due - Date.now()));
  }

  async #poll(): Promise<void> {
    const waiting = this.#state;
    const deviceCode = this.#deviceCode;
    if (waiting.step !== "waiting" || deviceCode === undefined) return;
    if (Date.now() >= waiting.expiresAt) {
      this.#end({ kind: "expired" });
      return;
    }
    this.#polling = true;
    const polled = await settle(
      this.#client.POST("/api/v1/auth/device/poll", { body: { device_code: deviceCode } }),
    );
    this.#polling = false;
    const next = Date.now() + this.#interval;
    if (this.#cancelled()) {
      const token = polled.ok ? polled.data.token : undefined;
      if (typeof token === "string") await this.#signOut(token);
      return;
    }
    if (!polled.ok) {
      const { failure } = polled;
      if (failure.kind === "api" && failure.status === 401) {
        this.#fail(
          "The daemon no longer has this request, for example because it restarted. Start again.",
        );
        return;
      }
      if (failure.kind === "denied") {
        this.#fail(
          failure.error.code === "reauthentication_required"
            ? "The approval came too long after signing in with the passkey. Start again, and approve right after signing in."
            : failure.error.message,
        );
        return;
      }
      this.#set({ ...waiting, unreachable: true });
      this.#schedule(next);
      return;
    }
    const { status, token, user } = polled.data;
    switch (status) {
      case "authorization_pending":
        this.#set({ ...waiting, unreachable: false });
        this.#schedule(next);
        return;
      case "slow_down":
        this.#interval += 5_000;
        this.#set({ ...waiting, unreachable: false });
        this.#schedule(Date.now() + this.#interval);
        return;
      case "denied":
        this.#end({ kind: "denied" });
        return;
      case "complete":
        if (typeof token !== "string" || user === undefined || user === null) {
          this.#fail("The daemon approved the sign-in but sent no session.");
          return;
        }
        await this.#verify(token, user);
        return;
      default:
        this.#fail(`The daemon answered "${status}", which this app doesn't know.`);
    }
  }

  /** A client of the daemon that signs its requests with `token`. */
  #session(token: string): Client {
    return createClient({
      baseUrl: this.origin,
      authorization: () => `Bearer ${token}`,
      ...(this.#fetch === undefined ? {} : { fetch: this.#fetch }),
    });
  }

  /**
   * Reads the daemon with the session `token` of `user`: who it signs in,
   * the overview and the applications. Signs the session out if any read
   * fails or the sign-in was cancelled meanwhile.
   */
  async #verify(token: string, user: Schemas["User"]): Promise<void> {
    this.#set({ step: "verifying" });
    const session = this.#session(token);
    const { signal } = this.#abort;
    const [me, overview, applications] = await Promise.all([
      settle(session.GET("/api/v1/auth/me", { signal })),
      settle(session.GET("/api/v1/overview", { signal })),
      this.#applications(session, signal),
    ]);
    if (this.#cancelled()) return this.#signOut(token);
    for (const result of [me, overview, applications]) {
      if (!result.ok) {
        await this.#signOut(token);
        this.#fail(`The new session didn't work: ${describe(result.failure)}`);
        return;
      }
    }
    if (!me.ok || !overview.ok || !applications.ok) return;
    if (!("user" in me.data) || me.data.user.id !== user.id) {
      await this.#signOut(token);
      this.#fail("The new session signs in someone other than the approver.");
      return;
    }
    const { host } = new URL(this.origin);
    this.#set({
      step: "signed_in",
      profile: {
        id: host,
        name: host,
        origin: this.origin,
        session: { account: user, client: session },
        overview: overview.data.data,
        applications: applications.data,
      },
    });
  }

  /** Every application `session` may read, page by page. */
  async #applications(
    session: Client,
    signal: AbortSignal,
  ): Promise<Result<Schemas["ApplicationSummary"][]>> {
    const items: Schemas["ApplicationSummary"][] = [];
    let cursor: string | undefined;
    for (;;) {
      const page = await settle(
        session.GET("/api/v1/applications", {
          params: { query: cursor === undefined ? {} : { cursor } },
          signal,
        }),
      );
      if (!page.ok) return page;
      items.push(...page.data.data.items);
      cursor = page.data.data.next_cursor ?? undefined;
      if (cursor === undefined) return { ...page, data: items };
    }
  }

  /** Revokes session `token` on the daemon, as far as it can be reached. */
  async #signOut(token: string): Promise<void> {
    await settle(this.#session(token).POST("/api/v1/auth/logout"));
  }
}
