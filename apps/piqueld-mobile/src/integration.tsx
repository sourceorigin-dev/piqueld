import { settle, type Result, type Schemas } from "@piqueld/client";
import { useState, type ReactNode } from "react";
import { Keyboard } from "react-native";

import { Read } from "./browse.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { sampleStatus } from "./sample.ts";
import { failure } from "./session.ts";
import { Row } from "./ui.tsx";

export interface Connection {
  profile: ViewProfile;
}

export async function readResult<T>(request: Promise<Result<{ data: T }>>) {
  const result = await request;
  if (!result.ok) throw failure(result.failure);
  return result.data.data;
}

/** A row that opens in place to what it edits. It doesn’t open without `children`. */
export function Editor({
  title,
  detail,
  children,
  value,
}: {
  title: string;
  detail: string;
  children?: ReactNode;
  value?: string;
}) {
  const [open, setOpen] = useState(false);
  const edit =
    children === undefined || children === false
      ? {}
      : {
          expanded: open,
          onPress: () => {
            Keyboard.dismiss();
            setOpen(!open);
          },
        };
  return (
    <>
      <Row title={title} detail={detail} {...(value === undefined ? {} : { value })} {...edit} />
      {open && children}
    </>
  );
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
