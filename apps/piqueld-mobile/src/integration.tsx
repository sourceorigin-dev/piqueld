import { type Client, type Result } from "@piqueld/client";
import { useState, type ReactNode } from "react";
import { Keyboard, Text, View, type TextInputProps } from "react-native";

import { useChange } from "./change.ts";
import { permitted } from "./commands.ts";
import type { ViewProfile } from "./profileScreen.tsx";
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
  function save<T>(
    title: string,
    message: string,
    verb: string,
    destructive: boolean,
    run: Request<T>,
    accepted: (data: T) => void,
  ) {
    Keyboard.dismiss();
    confirm(title, message, verb, destructive, checked(run), accepted);
  }
  function preview<T>(run: Request<T>, accepted: (data: T) => void, example: T) {
    Keyboard.dismiss();
    if (sample) accepted(example);
    else void send(checked(run), accepted);
  }
  return { pending, editable, save, preview };
}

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

export function Input({ label, ...props }: { label: string } & TextInputProps) {
  const palette = usePalette();
  return (
    <View style={{ marginHorizontal: 14, marginVertical: 8, gap: 5 }}>
      <Text style={{ color: palette.muted, fontWeight: "500", fontSize: 13 }}>{label}</Text>
      <View style={{ backgroundColor: palette.page, borderRadius: 10 }}>
        <Field
          label={label}
          placeholder={label}
          autoCorrect={false}
          autoCapitalize="none"
          {...props}
        />
      </View>
    </View>
  );
}
