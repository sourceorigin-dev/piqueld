import type { Client } from "@piqueld/client";
import { QueryClient, queryOptions } from "@tanstack/react-query";

import { liveness, readHealth } from "./health.ts";
import {
  daemon,
  readAccount,
  readInstallation,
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
}

interface Storage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

const index = "piqueld.profiles.v1";

function valid(profile: Profile): boolean {
  const url = new URL(profile.origin);
  return (
    /^profile-[0-9]+$/.test(profile.id) &&
    Number.isSafeInteger(profile.generation) &&
    (profile.pins === undefined ||
      (Array.isArray(profile.pins) && profile.pins.every((id) => typeof id === "string"))) &&
    typeof profile.name === "string" &&
    url.protocol === "https:" &&
    url.origin === profile.origin &&
    typeof profile.account.id === "string" &&
    typeof profile.account.username === "string"
  );
}

/** The most recently selected profile comes first. Tokens stay in their own keychain items. */
export class Profiles {
  readonly queries = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Infinity } },
  });
  readonly #storage: Storage;
  readonly #fetch: Transport;
  readonly #listeners = new Set<() => void>();
  #list: readonly Profile[] | undefined;
  #next = 1;

  constructor(storage: Storage, fetch: Transport = globalThis.fetch) {
    this.#storage = storage;
    this.#fetch = fetch;
    this.restore();
  }

  restore = (): void => {
    try {
      const saved = JSON.parse(this.#storage.getItem(index) ?? "[]") as Profile[];
      if (!saved.every(valid) || new Set(saved.map((p) => p.id)).size !== saved.length) {
        this.#publish(undefined);
        return;
      }
      this.#publish(
        saved.map((profile) => {
          this.#next = Math.max(this.#next, Number(profile.id.slice("profile-".length)) + 1);
          return { ...profile, signedIn: this.#token(profile) !== undefined };
        }),
      );
    } catch {
      this.#publish(undefined);
    }
  };

  list = (): readonly Profile[] | undefined => this.#list;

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
    } catch (error) {
      this.#revoke(profile, token);
      throw error;
    }
    if (oldToken !== undefined && oldToken !== token) this.#revoke(profile, oldToken);
    return profile;
  }

  /** Resolve actions opened before a name change, but never against a newer login. */
  #resolve(profile: Profile): Profile | undefined {
    return this.#list?.find(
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
    this.#storage.setItem(profile.id, "");
    this.queries.removeQueries({ queryKey: [profile.id] });
    const signedOut = list.map((p) => (p === profile ? { ...profile, signedIn: false } : p));
    this.#publish(signedOut);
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
    void revoke(daemon(profile.origin, this.#fetch, token)).then((confirmed) => {
      if (!confirmed) this.onUnconfirmed?.(profile);
    });
  }

  #key(profile: Profile, resource: string) {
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
    return this.#query(profile, "health", readHealth);
  }

  query(profile: Profile, selection?: Selection) {
    const installation = this.#query(profile, "installation", (...args) => {
      void this.queries.resetQueries({ queryKey: this.health(profile).queryKey });
      return readInstallation(...args, selection);
    });
    const key = installation.queryKey;
    return {
      ...installation,
      queryKey:
        selection === undefined ? key : [...key, selection.application, selection.environment],
      staleTime: 0,
    };
  }

  #query<T extends { account: Login["account"] }>(
    profile: Profile,
    resource: string,
    read: (session: Client, accountId: string, signal: AbortSignal) => Promise<T>,
  ) {
    return queryOptions({
      queryKey: this.#key(profile, resource),
      queryFn: async ({ signal }) => {
        this.#requireSelected(profile);
        try {
          const token = this.#token(profile);
          if (token === undefined) throw new SessionExpired("Sign in again.");
          const { account, ...data } = await read(
            daemon(profile.origin, this.#fetch, token),
            profile.account.id,
            signal,
          );
          signal.throwIfAborted();
          const list = this.list() ?? [];
          const current = list[0];
          if (current?.id === profile.id && current.account.username !== account.username) {
            this.#save([{ ...current, account }, ...list.slice(1)]);
          }
          return data;
        } catch (error) {
          const current = this.list()?.[0];
          if (!signal.aborted && current !== undefined && this.#resolve(profile) === current) {
            if (error instanceof SessionExpired) this.#forget(current);
            if (error instanceof ResourceUnavailable) {
              void this.queries.invalidateQueries({ queryKey: this.query(current).queryKey });
            }
          }
          throw error;
        }
      },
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
        this.#resolve(profile) === this.list()?.[0] &&
        this.#token(profile) === token
      )
        this.#forget(profile);
      throw error;
    } finally {
      void this.queries.invalidateQueries({ queryKey: this.#key(profile, "installation") });
    }
  }

  /** Verify the selected account before reading a resource under its own cache key. */
  read<T>(
    profile: Profile,
    resource: string,
    load: (session: Client, signal: AbortSignal) => Promise<T>,
  ) {
    return this.#query(profile, resource, async (session, accountId, signal) => {
      const account = await readAccount(session, accountId, signal);
      return { account, result: await load(session, signal) };
    });
  }
}
