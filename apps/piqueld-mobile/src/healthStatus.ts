import type { Schemas } from "@piqueld/client";

import { unavailable } from "./health.ts";
import type { useHealth } from "./readiness.tsx";
import { PermissionDenied, responseObject } from "./session.ts";
import { checkStatus } from "./status.ts";
import type { Tone } from "./theme.ts";
import type { RowProps } from "./ui.tsx";

export interface Check {
  title: string;
  value: string;
  tone: Tone;
  detail?: string;
}

const names = { database: "Database", docker: "Docker", swarm: "Swarm" } as const;

/** Each dependency the daemon checks before it deploys, as a row. */
export function checks({ data, error }: ReturnType<typeof useHealth>): Check[] {
  const failed = data?.dependencies.error ?? error;
  const status = data?.dependencies.data;
  if (status === undefined)
    return failed === null ? [] : [{ title: "Checks", ...failure(failed), detail: failed.message }];
  const ingress = responseObject(status.ingress);
  return [
    ...(["database", "docker", "swarm"] as const).map((key) => {
      const check = status[key];
      return check.status === "ready"
        ? { title: names[key], ...checkStatus.ready }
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
  ingress: Schemas["IngressStatus"] | Schemas["PrivateIngressStatus"],
): Check {
  const { enabled, healthy, message, readiness } = ingress;
  const detail = message === "" ? {} : { detail: message };
  if (typeof readiness === "string" && Object.hasOwn(checkStatus, readiness))
    return { title, ...checkStatus[readiness], ...detail };
  if (!enabled && (healthy || message === "")) return { title, ...checkStatus.disabled };
  if (healthy) return { title, value: "Healthy", tone: "ok" };
  return { title, value: "Unhealthy", tone: "warn", ...detail };
}

type Summary = Pick<RowProps, "value" | "tone" | "busy">;

/** The Daemon row and details on Home, and the Health row on Server. */
export function summary(rows: Check[]): { home: Summary; server: Summary; details: Check[] } {
  const details = rows.filter(({ tone }) => tone !== "ok" && tone !== "muted");
  const failed =
    details.find(({ tone }) => tone === "bad") ?? details.find(({ tone }) => tone === "warn");
  if (failed !== undefined)
    return {
      home: { value: "Needs attention", tone: "warn" },
      server: { value: failed.title, tone: failed.tone },
      details,
    };
  if (details.length > 0)
    return { home: checkStatus.pending, server: checkStatus.pending, details };
  if (rows.some(({ tone }) => tone === "ok"))
    return { home: { value: "Ready to deploy", tone: "ok" }, server: checkStatus.ready, details };
  const status = rows[0] === undefined ? { busy: true } : { value: rows[0].value };
  return { home: status, server: status, details };
}
