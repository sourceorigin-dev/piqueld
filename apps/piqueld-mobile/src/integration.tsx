import { settle, type Client, type Result, type Schemas } from "@piqueld/client";
import { useState, type ReactNode } from "react";
import { Keyboard, StyleSheet, Text, View, type TextInputProps } from "react-native";

import { Read } from "./browse.tsx";
import { useChange } from "./change.ts";
import { permitted } from "./commands.ts";
import type { ViewProfile } from "./profileScreen.tsx";
import { sampleStatus } from "./sample.ts";
import { failure } from "./session.ts";
import { usePalette } from "./theme.ts";
import { Field, Row } from "./ui.tsx";

export interface Connection {
  profile: ViewProfile;
}
type Request<T> = (client: Client, signal: AbortSignal) => Promise<Result<{ data: T }>>;

export async function readResult<T>(request: Promise<Result<{ data: T }>>) {
  const result = await request;
  if (!result.ok) throw failure(result.failure);
  return result.data.data;
}

export function useIntegration(profile: ViewProfile) {
  const { pending, sample, confirm, send } = useChange(profile);
  const editable = sample || permitted(profile, undefined, "settings:manage");
  function checked<T>(run: Request<T>) {
    return (
      client: Client,
      current: Parameters<typeof permitted>[0],
      _: string,
      signal: AbortSignal,
    ) => {
      if (!permitted(current, undefined, "settings:manage"))
        throw new Error("You need settings:manage.");
      return readResult(run(client, signal));
    };
  }
  /** Confirm a change, send it, then show `accepted` or hand its result on. */
  function save<T>(
    title: string,
    message: string,
    verb: string,
    destructive: boolean,
    run: Request<T>,
    accepted: string | ((data: T) => void),
  ) {
    Keyboard.dismiss();
    confirm(title, message, verb, destructive, checked(run), accepted);
  }
  /** Ask the daemon without changing anything. The sample gets `example`. */
  function check<T>(run: Request<T>, accepted: (data: T) => void, example: T) {
    Keyboard.dismiss();
    if (sample) accepted(example);
    else void send(checked(run), accepted);
  }
  return { pending, editable, save, check };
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

/** A text field of a form, under its label. */
export function Input({ label, ...props }: { label: string } & TextInputProps) {
  const palette = usePalette();
  return (
    <View style={styles.input}>
      <Text style={[styles.label, { color: palette.muted }]}>{label}</Text>
      <Field
        label={label}
        placeholder={label}
        autoCorrect={false}
        autoCapitalize="none"
        {...props}
        style={[styles.field, props.style]}
      />
    </View>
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

const styles = StyleSheet.create({
  input: { paddingHorizontal: 16, paddingTop: 10 },
  label: { fontSize: 13, fontWeight: "500" },
  field: { paddingHorizontal: 0, minHeight: 40, paddingTop: 4, paddingBottom: 10 },
});
