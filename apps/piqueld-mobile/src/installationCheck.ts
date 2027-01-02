import type { Schemas } from "@piqueld/client";

const results = {
  pass: { tone: "ok", value: "Passed" },
  warn: { tone: "warn", value: "Warning" },
  fail: { tone: "bad", value: "Failed" },
  skip: { tone: "muted", value: "Skipped" },
} as const;

const monitoring = {
  ready: "Active",
  pending: "Pending",
  degraded: "Unconfirmed",
  blocked: "Blocked",
  disabled: "Disabled",
  unconfigured: "Off",
} satisfies Record<Schemas["CheckState"], string>;

/** The check's verdict and detail, including the relay's last confirmed check-in. */
export function installationCheck({
  id,
  status,
  state,
  message,
  next_step,
}: Schemas["SystemCheck"]) {
  const result = results[status];
  const heartbeat = id === "heartbeat";
  return {
    title: heartbeat ? "Daemon heartbeat" : id.replaceAll("_", " ").toUpperCase(),
    detail: [message, next_step].filter(Boolean).join("\n"),
    tone: result.tone,
    value: heartbeat && typeof state === "string" ? monitoring[state] : result.value,
  };
}
