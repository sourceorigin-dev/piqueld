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

type Transport = (request: Request, init: RequestInit) => Promise<Response>;

/** The dashboard returns here after either decision. */
export const RETURN_URI = "piqueld-mobile://auth/return";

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

/** Reject an empty or non-object JSON reply before using the generated fields. */
function responseObject<T>(value: T): T | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value : undefined;
}

/** Read the data object of an enveloped API reply. */
function envelope<T>(reply: { data: T }): T | undefined {
  return responseObject(responseObject(reply)?.data);
}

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
  readonly #fetch: NonNullable<ClientOptions["fetch"]>;
  readonly #client: Client;
  readonly #abort = new AbortController();
  readonly #listeners = new Set<() => void>();
  #state: SignInState = { step: "checking" };
  #deviceCode: string | undefined;
  /** Milliseconds between polls, the daemon's interval plus any `slow_down`. */
  #interval = 0;
  /** The next poll time in Unix milliseconds, or the expiry time while polling. */
  #nextAt = 0;
  #timer: ReturnType<typeof setTimeout> | undefined;

  private constructor(origin: string, fetch: Transport) {
    this.origin = origin;
    this.#fetch = (request) =>
      fetch(request, {
        redirect: "error",
        credentials: "omit",
        signal: AbortSignal.any([request.signal, AbortSignal.timeout(30_000)]),
      });
    this.#client = createClient({ baseUrl: origin, fetch: this.#fetch });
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
  static begin(origin: string, fetch: Transport = globalThis.fetch): SignIn {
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
    if (this.#state.step !== "waiting") return;
    clearTimeout(this.#timer);
    const now = Date.now();
    const { expiresAt } = this.#state;
    if (now >= expiresAt) {
      this.#end({ kind: "expired" });
      return;
    }
    const due = now >= this.#nextAt;
    if (due) this.#nextAt = expiresAt;
    this.#timer = setTimeout(
      () => {
        this.wake();
      },
      Math.min(this.#nextAt, expiresAt) - now,
    );
    if (due) void this.#poll(this.#state);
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
    if (responseObject(status.data)?.public_url !== this.origin) {
      this.#fail("The dashboard address doesn't match this daemon. Check the hostname and port.");
      return;
    }
    if (!status.data.initialized) {
      this.#fail(
        "This daemon has no account yet. Create the first one on the daemon host, then sign in.",
      );
      return;
    }
    const started = await settle(
      this.#client.POST("/api/v1/auth/device/start", { body: { client: "mobile" } }),
    );
    if (!started.ok) {
      if (!this.#cancelled()) this.#fail(describe(started.failure));
      return;
    }
    const start = responseObject(started.data);
    if (typeof start?.device_code !== "string" || start.device_code === "") {
      if (!this.#cancelled()) this.#fail("The dashboard didn't send a sign-in request.");
      return;
    }
    this.#deviceCode = start.device_code;
    if (this.#cancelled()) return this.#cancelRequest();
    if (start.client !== "mobile") {
      this.#fail("This daemon is too old to sign in the app. Update piqueld, then try again.");
      return this.#cancelRequest();
    }
    const link = start.verification_uri_complete;
    if (
      typeof start.user_code !== "string" ||
      !/^[A-Z2-9]{4}-[A-Z2-9]{4}$/.test(start.user_code) ||
      link !== `${this.origin}/dashboard/auth#device=${start.user_code}` ||
      !Number.isSafeInteger(start.interval) ||
      start.interval <= 0 ||
      !Number.isSafeInteger(start.expires_in) ||
      start.expires_in <= 0
    ) {
      this.#fail("The sign-in request is invalid. Check the dashboard address and try again.");
      return this.#cancelRequest();
    }
    this.#interval = start.interval * 1_000;
    const now = Date.now();
    this.#nextAt = now + this.#interval;
    this.#set({
      step: "waiting",
      userCode: start.user_code,
      link,
      requester: start.requester ?? undefined,
      expiresAt: now + start.expires_in * 1_000,
      unreachable: false,
    });
    this.wake();
  }

  /** A poll in flight leaves only the expiry timer running. */
  async #poll(waiting: Extract<SignInState, { step: "waiting" }>): Promise<void> {
    const deviceCode = this.#deviceCode;
    if (deviceCode === undefined) return;
    const polled = await settle(
      this.#client.POST("/api/v1/auth/device/poll", { body: { device_code: deviceCode } }),
    );
    clearTimeout(this.#timer);
    const reply = polled.ok ? responseObject(polled.data) : undefined;
    if (this.#state !== waiting || Date.now() >= waiting.expiresAt) {
      if (this.#state === waiting) this.#end({ kind: "expired" });
      if (typeof reply?.token === "string") await this.#signOut(reply.token);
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
      if (failure.kind === "denied" && failure.error.code === "reauthentication_required") {
        this.#fail("Start again and approve right after signing in with your passkey.");
        return;
      }
      const retry =
        failure.kind === "transport" ||
        ("status" in failure && (failure.status === 429 || failure.status >= 500));
      if (!retry) {
        this.#fail(describe(failure));
        return;
      }
      this.#resume(waiting, true);
      return;
    }
    switch (reply?.status) {
      case "authorization_pending":
      case "slow_down":
        if (reply.status === "slow_down") this.#interval += 5_000;
        this.#resume(waiting, false);
        return;
      case "denied":
        this.#end({ kind: "denied" });
        return;
      case "complete": {
        const { token, user } = reply;
        if (typeof token !== "string" || token === "") {
          this.#fail("The daemon approved the sign-in but sent no session.");
          return;
        }
        if (typeof user?.id !== "string" || user.id === "") {
          this.#fail("The dashboard didn't identify the approver.");
          return this.#signOut(token);
        }
        return this.#verify(token, user);
      }
      case undefined:
      default:
        this.#fail("The dashboard sent an unexpected sign-in response. Try again.");
    }
  }

  /** Schedule the next poll and update the connection status if it changed. */
  #resume(waiting: Extract<SignInState, { step: "waiting" }>, unreachable: boolean): void {
    this.#nextAt = Date.now() + this.#interval;
    if (waiting.unreachable !== unreachable) this.#set({ ...waiting, unreachable });
    this.wake();
  }

  /** A client of the daemon that signs its requests with `token`. */
  #session(token: string): Client {
    return createClient({
      baseUrl: this.origin,
      authorization: () => `Bearer ${token}`,
      fetch: this.#fetch,
    });
  }

  /**
   * Reads the daemon with the session `token` of `user`: who it signs in,
   * the applications and, when permitted, the overview. Signs the session
   * out on error or cancellation.
   */
  async #verify(token: string, user: Schemas["User"]): Promise<void> {
    this.#set({ step: "verifying" });
    const session = this.#session(token);
    const { signal } = this.#abort;
    const reject = (message: string): Promise<void> => {
      if (!this.#cancelled()) this.#fail(message);
      return this.#signOut(token);
    };
    const me = await settle(session.GET("/api/v1/auth/me", { signal }));
    if (!me.ok) return reject(describe(me.failure));
    if (
      responseObject(me.data) === undefined ||
      !("user" in me.data) ||
      responseObject(me.data.user)?.id !== user.id
    ) {
      return reject("The new session signs in someone other than the approver.");
    }
    if (this.#cancelled()) return this.#signOut(token);
    const [overview, applications] = await Promise.all([
      settle(session.GET("/api/v1/overview", { signal })),
      this.#applications(session, signal),
    ]);
    if (this.#cancelled()) return this.#signOut(token);
    if (!applications.ok) return reject(describe(applications.failure));
    let data: Schemas["Overview"] | undefined;
    if (overview.ok) {
      data = envelope(overview.data);
      if (!Array.isArray(data?.problems) || !Array.isArray(data.active)) {
        return reject("The dashboard sent an invalid overview.");
      }
    } else if (
      overview.failure.kind !== "denied" ||
      overview.failure.error.code !== "permission_denied"
    ) {
      return reject(describe(overview.failure));
    }
    const { host } = new URL(this.origin);
    this.#set({
      step: "signed_in",
      profile: {
        id: `daemon-${host}`,
        name: host,
        origin: this.origin,
        session: { account: me.data.user, client: session },
        overview: data,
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
    const seen = new Set<string>();
    let cursor: string | undefined;
    for (;;) {
      const page = await settle(
        session.GET("/api/v1/applications", {
          params: { query: cursor === undefined ? {} : { cursor } },
          signal,
        }),
      );
      if (!page.ok) return page;
      const data = envelope(page.data);
      cursor = data?.next_cursor ?? undefined;
      if (!Array.isArray(data?.items) || (cursor !== undefined && seen.has(cursor))) {
        return {
          ok: false,
          failure: {
            kind: "invalid_response",
            status: page.status,
            body: page.data,
            requestId: page.requestId,
          },
        };
      }
      items.push(...data.items);
      if (cursor === undefined) return { ...page, data: items };
      seen.add(cursor);
    }
  }

  /** Revokes session `token` on the daemon, as far as it can be reached. */
  async #signOut(token: string): Promise<void> {
    await settle(this.#session(token).POST("/api/v1/auth/logout"));
  }
}
