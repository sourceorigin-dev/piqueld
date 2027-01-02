import { router, Stack } from "expo-router";
import { useState, type ReactNode } from "react";
import { Keyboard } from "react-native";
import type { Schemas } from "@piqueld/client";

import { NEW, Unavailable, useItem } from "./browse.tsx";
import { useChange, type Confirmation } from "./change.ts";
import { configure, type Configuration, type Target } from "./commands.ts";
import { Menu } from "./filters.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { toast } from "./toast.tsx";
import { Button, Input, Row, Section, type RowProps } from "./ui.tsx";

/** The saved configuration a form edits, in its application. */
export interface Configured {
  profile: ViewProfile;
  application: Target["application"];
  spec: Partial<Schemas["ApplicationSpec"]>;
}

interface Review {
  title: string;
  message?: string;
  verb?: string;
  destructive?: boolean;
  edit: Configuration;
  done?: () => void;
  present?: (review: Confirmation) => void;
}

/** Saves one part of the configuration once confirmed. Saving never deploys. */
export function useSave({ profile, application }: Omit<Configured, "spec">, changed = false) {
  const { pending, confirm } = useChange(profile, changed);
  return {
    pending,
    save: ({ title, message, verb = "Save", destructive = false, edit, done, present }: Review) => {
      Keyboard.dismiss();
      confirm(
        title,
        [
          message,
          "Nothing deploys now. If the manifest comes from Git, its next update replaces this.",
        ]
          .filter(Boolean)
          .join("\n\n"),
        verb,
        destructive,
        (client, current, key, signal) =>
          configure(client, current, application, edit, key, signal),
        (generation) => {
          done?.();
          toast(`Saved revision ${String(generation)}. Deploy to apply it.`);
        },
        (simulation) => simulation.save(application, edit),
        present,
      );
    },
  };
}

/** A row that chooses one of `options`, which are values by what the menu calls them. */
export function Choice<V>({
  label,
  options,
  value,
  onChange,
}: {
  label: string;
  options: Readonly<Record<string, V>>;
  value: V;
  onChange: (value: V) => void;
}) {
  const entries = Object.entries(options);
  return (
    <Menu
      label={label}
      choices={entries.map(([key]) => key)}
      value={entries.find(([, option]) => option === value)?.[0] ?? "Choose"}
      onChange={(name) => {
        const selected = entries.find(([key]) => key === name);
        if (selected !== undefined) onChange(selected[1]);
      }}
    />
  );
}

/**
 * A field that holds a whole number, or null while it’s empty. With `variables`
 * it also takes text, for a setting that can be `${{ vars.name }}`.
 */
export function NumberInput({
  variables,
  value,
  onChange,
  ...input
}: {
  label: string;
  placeholder?: string;
} & (
  | {
      variables: true;
      value: number | string | null | undefined;
      onChange: (value: number | string | null) => void;
    }
  | {
      variables?: false;
      value: number | null | undefined;
      onChange: (value: number | null) => void;
    }
)) {
  return (
    <Input
      {...input}
      keyboardType={variables === true ? "numbers-and-punctuation" : "number-pad"}
      value={String(value ?? "")}
      onChangeText={(typed) => {
        const text = variables === true ? typed.trimStart() : typed.replace(/\D/g, "");
        if (variables === true && text !== "" && !/^\d+$/.test(text)) onChange(text);
        else onChange(text === "" ? null : Number(text));
      }}
    />
  );
}

/**
 * The form for one `noun` of the configuration, starting from `saved`, or from
 * `empty` for a new one. The save button appears once something differs.
 */
export function Form<T extends object>({
  noun,
  saved,
  empty,
  valid,
  edit,
  removal,
  children,
  ...context
}: Configured & {
  noun: string;
  saved?: T | undefined;
  empty: T;
  valid: (draft: T) => boolean;
  edit: (draft: T) => Configuration;
  /** What removing it does, and the edit that removes it. */
  removal?: { message: string; edit: Configuration } | undefined;
  children: (draft: T, change: (fields: Partial<T>) => void) => ReactNode;
}) {
  const [draft, setDraft] = useState(saved ?? empty);
  const changed = JSON.stringify(draft) !== JSON.stringify(saved ?? empty);
  const { pending, save } = useSave(context, changed);
  const done = () => {
    router.back();
  };
  const verb = saved === undefined ? "Add" : "Save";
  return (
    <>
      <Stack.Screen options={{ title: saved === undefined ? `New ${noun}` : `Edit ${noun}` }} />
      {children(draft, (fields) => {
        setDraft((current) => ({ ...current, ...fields }));
      })}
      {saved !== undefined && !changed ? null : (
        <Section>
          <Button
            primary
            title={`${verb} ${noun}`}
            disabled={pending || !valid(draft)}
            onPress={() => {
              save({ title: `${verb} this ${noun}?`, verb, edit: edit(draft), done });
            }}
          />
        </Section>
      )}
      {removal === undefined ? null : (
        <Section>
          <Button
            destructive
            title={`Remove ${noun}`}
            disabled={pending}
            onPress={() => {
              save({
                title: `Remove this ${noun}?`,
                message: removal.message,
                verb: "Remove",
                destructive: true,
                edit: removal.edit,
                done,
              });
            }}
          />
        </Section>
      )}
    </>
  );
}

/** Where a part of the configuration is, and what of it is open. */
export interface PartProps extends Configured {
  editable: boolean;
  /** The item of the manifest screen that stands for this part. */
  path: string;
  /** What is open within the part: nothing for its list, else an item’s position or `NEW`. */
  at: readonly string[];
}

export interface ServicePartProps extends PartProps {
  service: Schemas["Service"];
}

/**
 * A list of the configuration whose rows open a form each, or the form of the
 * item that is open. Saving or removing an item saves the whole list.
 */
export function Items<T extends object>({
  path,
  at: [at],
  editable,
  title,
  noun,
  footer,
  items,
  row,
  empty,
  valid,
  edit,
  removal,
  children,
  ...context
}: PartProps & {
  title?: string;
  noun: string;
  footer?: string;
  items: readonly T[];
  row: (item: T) => Pick<RowProps, "title" | "detail" | "value">;
  empty: T;
  /** Whether an item can be saved beside the others. */
  valid: (item: T, others: readonly T[]) => boolean;
  edit: (items: T[]) => Configuration;
  /** What removing an item does. */
  removal: string;
  children: (item: T, change: (fields: Partial<T>) => void) => ReactNode;
}) {
  const { open } = useItem();
  if (at !== undefined) {
    const saved = items[Number(at)];
    const others = items.filter((other) => other !== saved);
    if (at !== NEW && saved === undefined) return <Unavailable />;
    return (
      <Form
        {...context}
        noun={noun}
        saved={saved}
        empty={empty}
        valid={(item) => valid(item, others)}
        edit={(item) =>
          edit(
            saved === undefined
              ? [...items, item]
              : items.map((other) => (other === saved ? item : other)),
          )
        }
        removal={saved === undefined ? undefined : { message: removal, edit: edit(others) }}
      >
        {children}
      </Form>
    );
  }
  if (!editable && items.length === 0) return null;
  return (
    <Section
      {...(title === undefined ? {} : { title })}
      {...(footer === undefined || !editable ? {} : { footer })}
    >
      {items.map((item, index) => (
        <Row
          key={index}
          {...row(item)}
          {...(editable
            ? {
                onPress: () => {
                  open(`${path}/${String(index)}`);
                },
              }
            : {})}
        />
      ))}
      {editable ? (
        <Button
          title={`Add ${noun}`}
          onPress={() => {
            open(`${path}/${NEW}`);
          }}
        />
      ) : null}
    </Section>
  );
}
