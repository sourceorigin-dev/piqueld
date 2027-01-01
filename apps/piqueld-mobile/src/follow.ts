import { settle, type Client, type Schemas } from "@piqueld/client";

import { isRecord } from "./json.ts";
import { failure, PermissionDenied } from "./session.ts";

type Line = Schemas["LogRecord"];
export interface Filter {
  service?: string;
  stream?: Schemas["LogStream"];
}

/** Read the daemon's single-line JSON events, preserving partial UTF-8 characters and frames. */
export async function followLogs(
  client: Client,
  signal: AbortSignal,
  id: string,
  filter: Filter,
  after: string | undefined,
  append: (lines: Line[]) => void,
) {
  const result = await settle(
    client.GET("/api/v1/environments/{id}/logs/stream", {
      params: { path: { id }, query: { ...filter, ...(after === undefined ? {} : { after }) } },
      headers: { Accept: "text/event-stream" },
      parseAs: "stream",
      signal,
    }),
  );
  if (!result.ok) throw failure(result.failure);
  const reader = result.data?.getReader();
  if (reader === undefined)
    throw new Error("Streaming is unavailable. Refresh to read recent output.");
  const decoder = new TextDecoder();
  let pending = "";
  try {
    for (;;) {
      const chunk = await reader.read();
      signal.throwIfAborted();
      if (chunk.done) throw new Error("The daemon closed the log stream.");
      const events = (pending + decoder.decode(chunk.value, { stream: true })).split(/\r?\n\r?\n/);
      pending = events.pop() ?? "";
      if (pending.length > 1048576)
        throw new Error("The dashboard returned an oversized log event.");
      const batch: Line[] = [];
      for (const event of events) {
        const lines = event.split(/\r?\n/);
        const name = lines
          .find((line) => line.startsWith("event:"))
          ?.slice(6)
          .trim();
        if (name === "access_ended") throw new PermissionDenied("Access to this output ended.");
        if (name === "stream_error")
          throw new Error("The daemon could no longer read Docker output.");
        if (name !== "log") continue;
        const data = lines.find((line) => line.startsWith("data:"))?.slice(5);
        const line: unknown = JSON.parse(data ?? "null");
        if (
          !isRecord(line) ||
          typeof line.message !== "string" ||
          typeof line.task_id !== "string" ||
          typeof line.timestamp !== "string" ||
          typeof line.service !== "string" ||
          typeof line.stream !== "string" ||
          (filter.service !== undefined && filter.service !== line.service) ||
          (filter.stream !== undefined && filter.stream !== line.stream)
        )
          throw new Error("The dashboard returned an unexpected log line.");
        const { message, task_id, timestamp, service, stream } = line;
        batch.push({ message, task_id, timestamp, service, stream });
      }
      if (batch.length > 0) append(batch);
    }
  } finally {
    if (!signal.aborted) await reader.cancel();
    reader.releaseLock();
  }
}
