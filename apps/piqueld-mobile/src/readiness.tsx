import type { Schemas } from "@piqueld/client";

import { polling, unavailable, type Health } from "./health.ts";
import { profiles, useLive, type ViewProfile } from "./profileScreen.tsx";
import type { Profile } from "./profiles.ts";
import { sampleHealth } from "./sample.ts";
import { PermissionDenied, responseObject } from "./session.ts";
import type { Tone } from "./theme.ts";
import type { RowProps } from "./ui.tsx";

/** The daemon’s checks and the applications’ problems, read again while the screen is in front. */
export function useHealth(profile: ViewProfile | Profile): {
  data?: Health | undefined;
  error: Error | null;
} {
  const query = useLive(profile, (login) => ({ ...profiles.health(login), ...polling }));
  return profile.origin === undefined
    ? {
        data: { ...sampleHealth, applications: { data: profile.simulation.overview } },
        error: null,
      }
    : query;
}

/** Whether the daemon answers at its public address, without signing in. */
export function useLiveness(profile: ViewProfile): RowProps {
  const title = "HTTPS address";
  const { data, error } = useLive(profile, (login) => ({
    ...profiles.liveness(login),
    ...polling,
  }));
  if (profile.origin === undefined) return { title, value: "Answering", tone: "ok" };
  if (error !== null) return { title, value: "Unreachable", tone: "warn", detail: error.message };
  if (data === undefined) return { title, busy: true };
  return data
    ? { title, value: "Answering", tone: "ok" }
    : { title, value: "Unexpected reply", tone: "warn" };
}

const names = { database: "Database", docker: "Docker", swarm: "Swarm" } as const;

/** Each dependency the daemon checks before it deploys, as a row. */
export function checks({ data, error }: ReturnType<typeof useHealth>): RowProps[] {
  const failed = data?.dependencies.error ?? error;
  const status = data?.dependencies.data;
  if (status === undefined)
    return failed === null ? [] : [{ title: "Checks", ...failure(failed), detail: failed.message }];
  const ingress = responseObject(status.ingress);
  return [
    ...(["database", "docker", "swarm"] as const).map((key) => {
      const check = status[key];
      return check.status === "ready"
        ? { title: names[key], value: "Ready", tone: "ok" as const }
        : { title: names[key], value: "Failed", tone: "bad" as const, detail: check.message };
    }),
    ...(ingress === undefined ? [] : [route("HTTPS ingress", ingress)]),
    ...(ingress?.private?.enabled === true ? [route("Private traffic", ingress.private)] : []),
  ];
}

/** How a check that couldn’t be read shows. */
export function failure(error: Error): { value: string; tone: Tone } {
  return {
    value: unavailable(error),
    tone: error instanceof PermissionDenied ? "muted" : "warn",
  };
}

function route(
  title: string,
  { enabled, healthy, message }: Pick<Schemas["IngressStatus"], "enabled" | "healthy" | "message">,
): RowProps {
  if (!enabled && (healthy || message === "")) return { title, value: "Off" };
  if (healthy) return { title, value: "Healthy", tone: "ok" };
  return {
    title,
    value: "Unhealthy",
    tone: "warn",
    ...(message === "" ? {} : { detail: message }),
  };
}
