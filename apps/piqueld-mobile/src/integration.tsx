import { settle, type Result, type Schemas } from "@piqueld/client";
import { type ReactNode } from "react";

import { Read } from "./browse.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { sampleStatus } from "./sample.ts";
import { failure } from "./session.ts";

interface Connection {
  profile: ViewProfile;
}

async function readResult<T>(request: Promise<Result<{ data: T }>>) {
  const result = await request;
  if (!result.ok) throw failure(result.failure);
  return result.data.data;
}

/** Reads the daemon’s status, for the parts of it a screen shows. */
export function SystemStatus({
  profile,
  label,
  children,
}: Connection & { label: string; children: (status: Schemas["SystemStatus"]) => ReactNode }) {
  return (
    <Read
      profile={profile}
      resource="system/status"
      label={label}
      sample={() => sampleStatus}
      load={(client, signal) => readResult(settle(client.GET("/api/v1/system/status", { signal })))}
    >
      {children}
    </Read>
  );
}
