import { settle, type Client, type Schemas } from "@piqueld/client";

import { versionName } from "./releaseNotes.ts";
import { envelope, failure } from "./session.ts";
import type { Tone } from "./theme.ts";

export type Status = Schemas["UpdateStatus"];
type Run = Schemas["UpdateRun"];

/** The update, rollback or restore in progress, if there is one. */
export function activeRun(status: Status | undefined): Run | undefined {
  const run = status?.run ?? undefined;
  return typeof run?.finished_at_ms === "number" ? undefined : run;
}

/** What `run` does, such as `Updating to 0.4.0`, or how it ended, such as `Updated to 0.4.0`. */
export function runTitle({ action, state, version }: Run): string {
  const to = typeof version === "string" ? ` to ${versionName(version)}` : "";
  const [doing, done, name] =
    action === "restore"
      ? ["Restoring a backup", "Backup restored", "Restore"]
      : action === "rollback"
        ? [`Rolling back${to}`, `Rolled back${to}`, `Roll back${to}`]
        : [`Updating${to}`, `Updated${to}`, `Update${to}`];
  return state === "succeeded" ? done : state === "failed" ? `${name} failed` : doing;
}

/** How a finished run went. */
export function runTone({ state }: Run): Tone {
  return state === "succeeded" ? "ok" : state === "failed" ? "bad" : "muted";
}

/**
 * The steps of `run`, and the one it is on. The daemon stops answering while
 * it restarts, and reconnecting starts once the build it installs answers.
 */
export function runSteps({ action, phase, version }: Run, current: string) {
  const back = phase === "rolling_back";
  return {
    steps: [
      action === "restore" ? "Restore the backup" : action === "rollback" ? "Prepare" : "Download",
      action === "update" ? "Back up and restart" : "Restart",
      back ? "Go back to the previous build" : "Check the new build",
    ],
    step:
      back || (phase === "restarting" && version === current) ? 2 : phase === "restarting" ? 1 : 0,
  };
}
export type Task = "Check" | "Update" | "Roll back" | Schemas["DatabaseBackup"];

export async function updates(client: Client, signal: AbortSignal) {
  const response = await settle(client.GET("/api/v1/system/updates", { signal }));
  if (!response.ok) throw failure(response.failure);
  const data = envelope(response.data);
  if (typeof data?.current.number !== "string") throw new Error("Missing update status.");
  return data;
}

export async function perform(client: Client, signal: AbortSignal, reviewed: Status, task: Task) {
  if (task !== "Check") {
    const fresh = await updates(client, signal);
    if (
      fresh.install !== "script" ||
      fresh.current.number !== reviewed.current.number ||
      fresh.previous !== reviewed.previous ||
      fresh.latest?.version.number !== reviewed.latest?.version.number ||
      fresh.rollback_restores !== reviewed.rollback_restores ||
      fresh.channel !== reviewed.channel ||
      fresh.run?.started_at_ms !== reviewed.run?.started_at_ms ||
      (task === "Update" &&
        (!fresh.available || fresh.latest?.archive_sha256 !== reviewed.latest?.archive_sha256)) ||
      (task === "Roll back" &&
        (typeof fresh.previous !== "string" || typeof fresh.rollback_restores === "string")) ||
      (typeof task === "object" &&
        fresh.backups?.some(
          (item) => item.name === task.name && item.created_at_ms === task.created_at_ms,
        ) !== true)
    )
      throw new Error("The update or backup changed. Refresh and review it again.");
  }
  const result = await settle(
    task === "Check"
      ? client.POST("/api/v1/system/updates/check", { signal })
      : task === "Update"
        ? client.POST("/api/v1/system/updates/apply", { signal })
        : task === "Roll back"
          ? client.POST("/api/v1/system/updates/rollback", { signal })
          : client.POST("/api/v1/system/updates/restore", { signal, body: { backup: task.name } }),
  );
  if (!result.ok) throw failure(result.failure);
  const data = envelope(result.data);
  if (data === undefined)
    throw new Error("No response from the updater. Check the running version.");
  return data;
}
