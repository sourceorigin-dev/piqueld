import type { Client } from "@piqueld/client";
import { infiniteQueryOptions, QueryClient, queryOptions } from "@tanstack/react-query";

import {
  changeAlerts,
  confirmed,
  readAlerts,
  Superseded,
  Unanswered,
  type AlertChange,
  type Alerts,
  type Kept,
  type Phone,
} from "./alerts.ts";
import { isRecord } from "./json.ts";
import { liveness, readHealth } from "./health.ts";
import {
  daemon,
  readInstallation,
  readPreview,
  revoke,
  ResourceUnavailable,
  SessionExpired,
  type Login,
  type Installation,
  type Selection,
  type Transport,
} from "./session.ts";

export class WrongAccount extends Error {}

export interface Profile {
  id: string;
  name: string;
  origin: string;
  account: Login["account"];
  signedIn: boolean;
  pins?: string[];
  generation: number;
  /** The key alerts name this login by, while they are on. */
  alertKey?: string | undefined;
  /** See {@link Kept.pending}. */
  pendingAlerts?: Kept["pending"];
}

/** Part of a list, and the cursor of the part after it. */
export interface Page<T, C extends string | number = string> {
  items: T[];
  next?: C | null | undefined;
}

interface Storage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

const hidden: readonly Profile[] = [];
const index = "piqueld.profiles.v1";

function valid(profile: unknown): profile is Profile {
  if (!isRecord(profile) || typeof profile.origin !== "string") return false;
  const url = new URL(profile.origin);
  return (
    typeof profile.id === "string" &&
    /^profile-[0-9]+$/.test(profile.id) &&
    Number.isSafeInteger(profile.generation) &&
    (profile.pins === undefined ||
      (Array.isArray(profile.pins) && profile.pins.every((id) => typeof id === "string"))) &&
    typeof profile.name === "string" &&
    url.protocol === "https:" &&
    url.origin === profile.origin &&
    isRecord(profile.account) &&
    typeof profile.signedIn === "boolean" &&
    typeof profile.account.id === "string" &&
    typeof profile.account.username === "string" &&
    ["undefined", "string"].includes(typeof profile.alertKey) &&
    (profile.pendingAlerts === undefined ||
      profile.pendingAlerts === "allow" ||
      profile.pendingAlerts === "stop")
  );
}

/** The most recently selected profile comes first. Tokens stay in their own keychain items. */
export class Profiles {
  readonly queries = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: 5000 } },
  });
  readonly #storage: Storage;
  readonly #fetch: Transport | undefined;
  readonly #listeners = new Set<() => void>();
  readonly #sent: Kept["sent"] = new Map();
  /** The last change to each profile's alerts, by the profile's ID. */
  readonly #changes = new Map<string, AbortController>();
  /** The last request of those changes, which the next one waits for. */
  readonly #requests = new Map<string, Promise<Alerts>>();
  #list: readonly Profile[] | undefined;
  #next = 1;
  #sample = false;

  constructor(storage: Storage, fetch?: Transport) {
    this.#storage = storage;
    this.#fetch = fetch;
    this.restore();
  }

  restore = (): void => {
    if (this.#sample) return;
    try {
      const saved: unknown = JSON.parse(this.#storage.getItem(index) ?? "[]");
      if (
        !Array.isArray(saved) ||
        !saved.every(valid) ||
        new Set(saved.map((p) => p.id)).size !== saved.length
      ) {
        this.#publish(undefined);
        return;
      }
      this.#publish(
        saved.map((profile) => {
          this.#next = Math.max(this.#next, Number(profile.id.slice("profile-".length)) + 1);
          return this.#token(profile) === undefined
            ? { ...profile, signedIn: false, alertKey: undefined, pendingAlerts: undefined }
            : { ...profile, signedIn: true };
        }),
      );
    } catch {
      this.#publish(undefined);
    }
  };

  list = (): readonly Profile[] | undefined => (this.#sample ? hidden : this.#list);

  /** Suspend saved profiles and cancel their reads until the sample closes. */
  enterSample = () => {
    this.#sample = true;
    this.queries.clear();
    this.#publish(this.#list);
    return () => {
      this.#sample = false;
      this.#publish(this.#list);
    };
  };

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  };

  #publish(list: readonly Profile[] | undefined): void {
    this.#list = list;
    for (const listener of this.#listeners) listener();
  }

  #token(profile: Profile): string | undefined {
    const value = this.#storage.getItem(profile.id);
    return value === null || value === "" ? undefined : value;
  }

  #save(list: readonly Profile[], token?: string): void {
    this.#storage.setItem(index, JSON.stringify(list));
    const selected = list[0];
    if (selected !== undefined && token !== undefined) {
      try {
        this.#storage.setItem(selected.id, token);
      } catch (error) {
        this.#storage.setItem(index, JSON.stringify(this.#list));
        throw error;
      }
      this.queries.clear();
    }
    this.#publish(list);
  }

  /** Select the login's exact origin and immutable account, keeping its local name. */
  add({ origin, account, token }: Login, expected?: Profile): Profile {
    const list = this.#list;
    if (this.#sample) throw new Error("Close Sample installation before signing in.");
    const previous = list?.find((p) => p.origin === origin && p.account.id === account.id);
    const profile = {
      id: previous?.id ?? `profile-${String(this.#next++)}`,
      name: previous?.name ?? new URL(origin).host,
      origin,
      account,
      signedIn: true,
      ...(previous?.pins === undefined ? {} : { pins: previous.pins }),
      generation: (previous?.generation ?? 0) + 1,
    };
    let oldToken;
    try {
      if (list === undefined) throw new Error("Profiles unavailable");
      if (
        expected !== undefined &&
        (previous === undefined || this.#resolve(expected) !== previous)
      ) {
        throw new WrongAccount("Approve with the account shown on this profile.");
      }
      oldToken = previous === undefined ? undefined : this.#token(previous);
      const next = [profile, ...list.filter((p) => p !== previous)];
      this.#save(next, token);
      this.#supersede(profile);
    } catch (error) {
      this.#revoke(profile, token);
      throw error;
    }
    if (oldToken !== undefined && oldToken !== token) this.#revoke(profile, oldToken);
    return profile;
  }

  /** Resolve actions opened before a name change, but never against a newer login. */
  #resolve(profile: Profile): Profile | undefined {
    return this.list()?.find(
      (p) =>
        p.id === profile.id &&
        p.generation === profile.generation &&
        p.origin === profile.origin &&
        p.account.id === profile.account.id,
    );
  }

  select(target: Profile): void {
    const profile = this.#resolve(target);
    const list = this.#list;
    if (profile === undefined || list === undefined) return;
    this.queries.clear();
    if (profile !== list[0]) this.#save([profile, ...list.filter((p) => p !== profile)]);
  }

  rename(profile: Profile, name: string): void {
    const current = this.#resolve(profile);
    if (name.trim() === "" || this.#list === undefined || current === undefined) return;
    this.#save(this.#list.map((p) => (p === current ? { ...current, name: name.trim() } : p)));
  }

  /** Toggle a shortcut for the selected login without saving names or status. */
  togglePin(profile: Profile, environment: string): void {
    this.#requireSelected(profile);
    const list = this.#list;
    const current = list?.[0];
    if (list === undefined || current === undefined) return;
    const pins = current.pins ?? [];
    const next = pins.includes(environment)
      ? pins.filter((id) => id !== environment)
      : [environment, ...pins];
    this.#save([{ ...current, pins: next }, ...list.slice(1)]);
  }

  #forget(profile: Profile): void {
    const list = this.#list;
    if (list === undefined) return;
    this.#supersede(profile);
    this.#storage.setItem(profile.id, "");
    this.queries.removeQueries({ queryKey: [profile.id] });
    const signedOut = {
      ...profile,
      signedIn: false,
      alertKey: undefined,
      pendingAlerts: undefined,
    };
    this.#publish(list.map((p) => (p === profile ? signedOut : p)));
  }

  /** Forget locally at once, then report whether the daemon confirmed logout. */
  end(target: Profile, remove: boolean): void {
    const profile = this.#resolve(target);
    if (profile === undefined || this.#list === undefined) return;
    const token = this.#token(profile);
    this.#forget(profile);
    if (token !== undefined) this.#revoke(profile, token);
    if (remove) this.#save(this.#list.filter((p) => p.id !== profile.id));
  }

  onUnconfirmed?: (profile: Profile) => void;

  #revoke(profile: Profile, token: string): void {
    const unconfirmed = () => {
      this.onUnconfirmed?.(profile);
    };
    revoke(daemon(profile.origin, this.#fetch, token)).then((confirmed) => {
      if (!confirmed) unconfirmed();
    }, unconfirmed);
  }

  onRefreshError?: (error: unknown) => void;

  #refreshFailed = (error: unknown) => {
    this.onRefreshError?.(error);
  };

  #invalidate(queryKey: readonly unknown[]) {
    this.queries.invalidateQueries({ queryKey }).catch(this.#refreshFailed);
  }

  #key(profile: Profile, resource: string): readonly unknown[] {
    return [profile.id, profile.origin, profile.account.id, profile.generation, resource];
  }

  #requireSelected(profile: Profile) {
    if (this.#list?.[0] === undefined || this.#resolve(profile) !== this.#list[0]) {
      throw new Error("Select this profile first.");
    }
  }

  liveness(profile: Profile) {
    return queryOptions({
      queryKey: this.#key(profile, "liveness"),
      queryFn: ({ signal }) => {
        this.#requireSelected(profile);
        return liveness(profile.origin, this.#fetch, signal);
      },
    });
  }

  health(profile: Profile) {
    return this.read(profile, "health", readHealth);
  }

  /** Read the visible applications, and confirm that the session still belongs to this account. */
  query(profile: Profile) {
    return this.read(profile, "installation", async (session, signal) => {
      const { account, ...installation } = await readInstallation(
        session,
        profile.account.id,
        signal,
      );
      signal.throwIfAborted();
      const [current, ...rest] = this.list() ?? [];
      if (current?.id === profile.id && current.account.username !== account.username)
        this.#save([{ ...current, account }, ...rest]);
      return installation;
    });
  }

  /** Read a preview, which the list of applications leaves out. */
  preview(profile: Profile, selection: Selection) {
    return this.read(profile, `preview/${selection.environment}`, async (session, signal) => {
      const preview = await readPreview(session, selection, signal);
      return preview ?? null;
    });
  }

  /** The profile an alert named `key` is about. */
  alerted(key: string): Profile | undefined {
    return this.#list?.find((p) => p.alertKey === key);
  }

  #kept(profile: Profile): Kept {
    const current = () => this.#resolve(profile);
    return {
      get key() {
        return current()?.alertKey;
      },
      get pending() {
        return current()?.pendingAlerts;
      },
      sent: this.#sent,
    };
  }

  #supersede(profile: Profile): void {
    this.#changes.get(profile.id)?.abort(new Superseded());
  }

  #keepAlerts(
    profile: Profile,
    alertKey: string | undefined,
    pendingAlerts?: Kept["pending"],
  ): void {
    const current = this.#resolve(profile);
    if (this.#list === undefined || current?.signedIn !== true) return;
    if (current.alertKey === alertKey && current.pendingAlerts === pendingAlerts) return;
    this.#save(this.#list.map((p) => (p === current ? { ...p, alertKey, pendingAlerts } : p)));
  }

  /** Keep what the daemon said of alerts, unless the user has yet to see that it ended them. */
  #keepAnswer(profile: Profile, answer: Alerts): void {
    const kept = this.#kept(profile);
    const { key, stopped, unconfirmed } = confirmed(answer, kept);
    if (stopped !== undefined) return;
    const open = unconfirmed === true || (key !== undefined && kept.pending === "stop");
    this.#keepAlerts(profile, key, open ? kept.pending : undefined);
  }

  /**
   * The user left the alerts that the daemon ended, with the key `stopped`. They saw that only
   * if the last read succeeded, as an error can hide it.
   */
  acknowledgeStopped(stopped: string): void {
    const profile = this.alerted(stopped);
    if (profile === undefined || profile.pendingAlerts !== undefined) return;
    const read = this.queries.getQueryState(this.#key(profile, "alerts"));
    if (read?.status === "success") this.#keepAlerts(profile, undefined);
  }

  /** Whether this phone is alerted about `profile`, giving its daemon the phone’s current token. */
  alerts(profile: Profile, phone: Phone) {
    const query = this.read(profile, "alerts", async (session, signal) => {
      const answer = await readAlerts(session, phone, this.#kept(profile), signal);
      signal.throwIfAborted();
      this.#keepAnswer(profile, answer);
      return answer;
    });
    const select = (answer: Alerts) => confirmed(answer, this.#kept(profile));
    return { ...query, staleTime: 0, select };
  }

  /**
   * Turn this phone's alerts on or off, or test them, and show the daemon's answer. An earlier
   * change is given up or, once sent, finishes first, so the last one wins. One that fails or is
   * given up reads the alerts again. If this phone can't save that they are off, that fails only
   * when an earlier turn-on is still saved, as they would stay unconfirmed.
   */
  async changeAlerts(profile: Profile, phone: Phone, change: AlertChange): Promise<Alerts> {
    this.#requireSelected(profile);
    const token = this.#token(profile);
    if (token === undefined) throw new SessionExpired("Sign in again.");
    this.#supersede(profile);
    const controller = new AbortController();
    const { signal } = controller;
    this.#changes.set(profile.id, controller);
    const query = this.alerts(profile, phone);
    await this.queries.cancelQueries(query);
    const session = daemon(profile.origin, this.#fetch, token);
    const kept = this.#kept(profile);
    const send = async (request: () => Promise<Alerts>) => {
      await this.#requests.get(profile.id)?.catch(() => undefined);
      signal.throwIfAborted();
      const { pending } = kept;
      if (change !== "test")
        this.#keepAlerts(profile, kept.key, pending === "allow" ? pending : change);
      const answer = request();
      this.#requests.set(profile.id, answer);
      const alerts = await answer.catch((error: unknown) => {
        if (!(error instanceof Unanswered)) this.#keepAlerts(profile, kept.key, pending);
        throw error;
      });
      if (this.#resolve(profile)?.signedIn === true) {
        this.queries.cancelQueries(query).catch(this.#refreshFailed);
        this.queries.setQueryData(query.queryKey, alerts);
        if (change === "test") this.#keepAnswer(profile, alerts);
        else
          try {
            this.#keepAlerts(profile, alerts.key);
          } catch (error) {
            if (kept.pending !== "stop") throw error;
          }
      }
      return alerts;
    };
    try {
      const alerts = await changeAlerts(session, phone, kept, change, send);
      signal.throwIfAborted();
      return confirmed(alerts, kept);
    } catch (error) {
      this.queries
        .cancelQueries(query)
        .then(() => {
          this.#invalidate(query.queryKey);
        })
        .catch(this.#refreshFailed);
      signal.throwIfAborted();
      const current = this.#resolve(profile);
      if (error instanceof SessionExpired && current !== undefined) this.#forget(current);
      throw error;
    }
  }

  /** Load with this profile’s session. An expired session signs the profile out. */
  async #load<T>(
    profile: Profile,
    signal: AbortSignal,
    load: (session: Client, signal: AbortSignal) => Promise<T>,
  ): Promise<T> {
    this.#requireSelected(profile);
    try {
      const token = this.#token(profile);
      if (token === undefined) throw new SessionExpired("Sign in again.");
      const data = await load(daemon(profile.origin, this.#fetch, token), signal);
      signal.throwIfAborted();
      return data;
    } catch (error) {
      const current = this.list()?.[0];
      if (!signal.aborted && current !== undefined && this.#resolve(profile) === current) {
        if (error instanceof SessionExpired) this.#forget(current);
        if (error instanceof ResourceUnavailable) this.#invalidate(this.query(current).queryKey);
      }
      throw error;
    }
  }

  /** Read a resource under its own cache key. */
  read<T>(
    profile: Profile,
    resource: string,
    load: (session: Client, signal: AbortSignal) => Promise<T>,
  ) {
    return queryOptions({
      queryKey: this.#key(profile, resource),
      queryFn: ({ signal }) => this.#load(profile, signal, load),
    });
  }

  /** Read a list page by page, each from the cursor the one before it ended with. */
  pages<T, C extends string | number>(
    profile: Profile,
    resource: string,
    load: (session: Client, signal: AbortSignal, cursor: C | undefined) => Promise<Page<T, C>>,
  ) {
    const initialPageParam: { cursor?: C } = {};
    return infiniteQueryOptions({
      queryKey: this.#key(profile, `pages/${resource}`),
      queryFn: ({ signal, pageParam }) =>
        this.#load(profile, signal, (session) => load(session, signal, pageParam.cursor)),
      initialPageParam,
      getNextPageParam: ({ next }, _, __, read) =>
        next === null || next === undefined || read.some(({ cursor }) => cursor === next)
          ? undefined
          : { cursor: next },
    });
  }

  /** Recheck this login and its current installation before sending one confirmed change. */
  async change<T>(
    profile: Profile,
    signal: AbortSignal,
    submit: (session: Client, installation: Installation, token: string) => Promise<T>,
    selection?: Selection,
  ) {
    this.#requireSelected(profile);
    const token = this.#token(profile);
    if (token === undefined) throw new SessionExpired("Sign in again.");
    const session = daemon(profile.origin, this.#fetch, token);
    try {
      const current = await readInstallation(session, profile.account.id, signal, selection);
      signal.throwIfAborted();
      this.#requireSelected(profile);
      if (this.#token(profile) !== token) throw new SessionExpired("Sign in again.");
      return await submit(session, current, token);
    } catch (error) {
      if (
        error instanceof SessionExpired &&
        this.list()?.[0] !== undefined &&
        this.#resolve(profile) === this.list()?.[0] &&
        this.#token(profile) === token
      )
        this.#forget(profile);
      throw error;
    } finally {
      this.#invalidate([profile.id]);
    }
  }
}
