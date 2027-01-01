/**
 * Signing in to a daemon's dashboard through device approval: the daemon's
 * approval page, opened in the system authentication browser, asks for the
 * passkey on the dashboard's own origin, and the app collects the session by
 * polling the daemon it started with. Nothing the browser hands back is read.
 */

import { settle, type Client, type Schemas } from "@piqueld/client";

import { WrongAccount, type Profile, type Profiles } from "./profiles.ts";
import {
  daemon,
  describe,
  readAccount,
  responseObject,
  revoke,
  type Transport,
  type Login,
} from "./session.ts";

type Save = (login: Login) => Profile;
interface Confirmation {
  profiles: Profiles;
  profile: Profile;
  action: Schemas["SensitiveAction"];
}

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
  /** The verified session was saved or the existing login was confirmed. */
  | { step: "signed_in"; profile: Profile }
  | { step: "ended"; ended: Ended };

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
  readonly #fetch: Transport;
  readonly #purpose: Save | Confirmation;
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

  private constructor(origin: string, purpose: Save | Confirmation, fetch: Transport) {
    this.origin = origin;
    this.#purpose = purpose;
    this.#fetch = fetch;
    this.#client = daemon(origin, fetch);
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
   * cancelling any sign-in already in progress. `save` stores the verified login.
   * `fetch` sends its requests, using the global `fetch` by default.
   */
  static begin(origin: string, save: Save, fetch: Transport = globalThis.fetch): SignIn {
    return SignIn.#begin(new SignIn(origin, save, fetch));
  }

  /** Confirm the existing login for one action. No new profile or token is saved. */
  static confirm(request: Confirmation, fetch: Transport = globalThis.fetch): SignIn {
    return SignIn.#begin(new SignIn(request.profile.origin, request, fetch));
  }

  static #begin(signIn: SignIn): SignIn {
    void SignIn.current?.cancel();
    SignIn.current = signIn;
    void signIn.#start().catch((error: unknown) => {
      if (!signIn.#cancelled())
        signIn.#fail(error instanceof Error ? error.message : "Couldn’t start approval.");
    });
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
    const confirmation = typeof this.#purpose === "function" ? undefined : this.#purpose;
    const started =
      confirmation === undefined
        ? await settle(
            this.#client.POST("/api/v1/auth/device/start", { body: { client: "mobile" } }),
          )
        : await confirmation.profiles.change(confirmation.profile, signal, (client) =>
            settle(
              client.POST("/api/v1/auth/device/confirm", {
                body: { client: "mobile", action: confirmation.action },
              }),
            ),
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
      start.confirms?.action !== confirmation?.action ||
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
        this.#fail("The request expired or is no longer available. Start again.");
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
        if (typeof this.#purpose !== "function") {
          if (
            (token !== undefined && token !== null) ||
            user?.id !== this.#purpose.profile.account.id
          ) {
            this.#fail("The dashboard did not confirm the expected account.");
            return;
          }
          this.#set({ step: "signed_in", profile: this.#purpose.profile });
          return;
        }
        if (typeof token !== "string" || token === "") {
          this.#fail("The daemon approved the sign-in but sent no session.");
          return;
        }
        if (typeof user?.id !== "string" || user.id === "") {
          this.#fail("The dashboard didn't identify the approver.");
          return this.#signOut(token);
        }
        return this.#verify(token, user, this.#purpose);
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

  /** Verify the approver and revoke a new session on failure or cancellation. */
  async #verify(token: string, user: Schemas["User"], save: Save): Promise<void> {
    this.#set({ step: "verifying" });
    const session = daemon(this.origin, this.#fetch, token);
    let account;
    try {
      account = await readAccount(session, user.id, this.#abort.signal);
    } catch (error) {
      if (!this.#cancelled())
        this.#fail(error instanceof Error ? error.message : "Can't check the session.");
      return this.#signOut(token);
    }
    if (this.#cancelled()) return this.#signOut(token);
    let profile;
    try {
      profile = save({ origin: this.origin, account, token });
    } catch (error) {
      this.#fail(
        error instanceof WrongAccount
          ? error.message
          : "Couldn’t save the login. Unlock this iPhone and try again.",
      );
      return;
    }
    this.#set({ step: "signed_in", profile });
  }

  async #signOut(token: string): Promise<void> {
    await revoke(daemon(this.origin, this.#fetch, token));
  }
}
