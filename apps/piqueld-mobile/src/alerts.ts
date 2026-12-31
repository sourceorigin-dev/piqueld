/** Alerts a daemon sends this phone about one profile, through the push relay and Apple. */
import { settle, type Client, type Result, type Schemas } from "@piqueld/client";

import { failure, responseObject, SessionExpired, Unreachable } from "./session.ts";

/** What the app needs from iOS to receive alerts. */
export interface Phone {
  /** Whether iOS shows this app's alerts. `ask` prompts for it, once per install. */
  allowed: (ask: boolean) => Promise<boolean>;
  /** Where Apple delivers this app's alerts. */
  device: () => Promise<Schemas["AllowPhoneAlerts"]>;
}

export interface Alerts {
  /** Whether an administrator registered the installation with a push relay. */
  available: boolean;
  /** The key each alert names the profile by, while its alerts are on. */
  key: string | undefined;
  /**
   * The daemon alerts, or may alert, this session by a key the app doesn't have, as when the
   * answer to turning alerts on was lost.
   */
  unconfirmed?: boolean;
  /** The key of alerts that the daemon ended, though the user didn't turn them off. */
  stopped?: string;
  /** Whether iOS shows this app's alerts. */
  allowed: boolean;
  /** Why the daemon may not have the phone's current token, while alerts are on. */
  problem?: string;
}

/** What the app keeps of a profile's alerts, as of now. */
export interface Kept {
  /** The key the user turned them on with. */
  key: string | undefined;
  /** The change sent to the daemon that it may have made, as no change was answered since. */
  pending: "allow" | "stop" | undefined;
  /** The token last given to a daemon since the app started, by key. */
  sent: Map<string, string>;
}

export type AlertChange = "allow" | "stop" | "test";

export class NotAllowed extends Error {}
/** A later change, or signing out, replaced this one. */
export class Superseded extends Error {}
/** Something other than an answer from piqueld, which may have made the change. */
export class Unanswered extends Unreachable {}

const path = "/api/v1/auth/phone-alerts";

function answered(result: Result<Schemas["PhoneAlerts"]>, allowed: boolean): Alerts {
  if (!result.ok) {
    const older = result.failure.kind === "api" && result.failure.status === 404;
    if (older) return { available: false, key: undefined, allowed };
    const error = failure(result.failure);
    throw ["transport", "cancelled", "invalid_response"].includes(result.failure.kind)
      ? new Unanswered(error.message)
      : error;
  }
  const data = responseObject(result.data);
  const key = data?.profile ?? undefined;
  if (
    typeof data?.available !== "boolean" ||
    (key !== undefined && (typeof key !== "string" || key === ""))
  ) {
    throw new Unanswered("The daemon sent an invalid answer about alerts.");
  }
  return { available: data.available, key, allowed };
}

/** What a daemon's answer means. Alerts are on only by the key `kept`: only the user adopts another. */
export function confirmed(alerts: Alerts, { key, pending }: Kept): Alerts {
  if (alerts.key === undefined && pending !== "allow")
    return key === undefined || pending === "stop" ? alerts : { ...alerts, stopped: key };
  if (alerts.key !== undefined && alerts.key === key) return alerts;
  return { ...alerts, key: undefined, unconfirmed: true };
}

/**
 * Read whether the alerts in `kept` are still on. While they are, also replace the phone's token
 * if it changed, which never turns them on again. If that fails, they are still on, with the
 * problem.
 */
export async function readAlerts(
  session: Client,
  phone: Phone,
  kept: Kept,
  signal: AbortSignal,
): Promise<Alerts> {
  const allowed = await phone.allowed(false);
  let alerts = answered(await settle(session.GET(path, { signal })), allowed);
  if (alerts.key !== undefined && alerts.key === kept.key && alerts.available && allowed) {
    try {
      const body = { ...(await phone.device()), profile: alerts.key };
      signal.throwIfAborted();
      if (kept.sent.get(body.profile) !== body.token) {
        alerts = answered(await settle(session.PUT(path, { body, signal })), allowed);
        kept.sent.set(body.profile, body.token);
      }
    } catch (error) {
      signal.throwIfAborted();
      if (error instanceof SessionExpired) throw error;
      alerts.problem = error instanceof Error ? error.message : String(error);
    }
  }
  return alerts;
}

/** Turn alerts on, off, or send a test to those in `kept`, making the request through `send`. */
export async function changeAlerts(
  session: Client,
  phone: Phone,
  kept: Kept,
  change: AlertChange,
  send: (request: () => Promise<Alerts>) => Promise<Alerts>,
): Promise<Alerts> {
  const allowed = await phone.allowed(change === "allow");
  switch (change) {
    case "allow": {
      if (!allowed) throw new NotAllowed("Allow notifications for piqueld in iOS Settings first.");
      const body = await phone.device();
      const alerts = await send(async () => {
        const answer = answered(await settle(session.PUT(path, { body })), allowed);
        if (answer.available && answer.key === undefined)
          throw new Unanswered("The daemon didn’t say whether it turned on alerts.");
        return answer;
      });
      if (alerts.key !== undefined) kept.sent.set(alerts.key, body.token);
      return alerts;
    }
    case "stop":
      return send(async () => answered(await settle(session.DELETE(path)), allowed));
    case "test":
      return send(async () =>
        answered(await settle(session.POST("/api/v1/auth/phone-alerts/test")), allowed),
      );
  }
}

/** The profile key an alert's payload carries. */
export function alertKey(payload: unknown): string | undefined {
  if (typeof payload !== "object" || payload === null || !("profile" in payload)) return undefined;
  return typeof payload.profile === "string" ? payload.profile : undefined;
}
