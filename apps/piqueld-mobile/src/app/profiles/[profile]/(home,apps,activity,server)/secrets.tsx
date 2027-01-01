import { settle, type Schemas } from "@piqueld/client";
import { router, Stack, useLocalSearchParams } from "expo-router";
import { useState } from "react";

import { NEW, Read, Unavailable, useItem, useSelection } from "@/browse.tsx";
import { useChange } from "@/change.ts";
import { permitted } from "@/commands.ts";
import { HeaderItems } from "@/header.tsx";
import { Input } from "@/integration.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { changeSecret, type SecretChange } from "@/secrets.ts";
import { resourceFailure } from "@/session.ts";
import { dateTime } from "@/time.ts";
import { toast } from "@/toast.tsx";
import { Button, Empty, Row, Section, Toggle } from "@/ui.tsx";

type Stored = Schemas["StoredSecret"];
type Access = Stored["access"];
type Item = Stored | Schemas["SecretMetadata"];

export default function Secrets() {
  return <ProfileScreen content={Content} />;
}
function Content({ profile }: { profile: ViewProfile }) {
  const params = useLocalSearchParams<{ environment?: string }>();
  const { item: selected, open } = useItem();
  const { application, environment } = useSelection(profile);
  const { sample, pending, confirm } = useChange(profile);
  if (
    application === undefined ||
    (params.environment !== undefined && environment === undefined) ||
    environment?.kind?.type === "preview"
  )
    return <Unavailable />;
  const app = application;
  const generated = environment !== undefined;
  const write = sample || permitted(profile, app.id, "secrets:write");
  const list = app.environments.filter((env) => env.kind?.type !== "preview" && !env.delete_intent);
  const describe = ({ environments, previews }: Access) =>
    `${
      environments === "all"
        ? "Every environment"
        : environments.only.length === 0
          ? "No environment"
          : environments.only.map((id) => list.find((row) => row.id === id)?.name ?? id).join(", ")
    }${previews === true ? " and previews" : ""}`;
  /** Confirm and send a change. Leaves the secret’s screen when it no longer belongs there. */
  function change(edit: SecretChange, title: string, message: string, verb: string) {
    const leaves = edit.kind === "delete" || (edit.kind === "value" && edit.existing === undefined);
    confirm(
      title,
      `${message} Running services keep what they have until the next deployment.`,
      verb,
      edit.kind === "delete" || edit.kind === "regenerate",
      (client, current, _, signal) => changeSecret(client, current, app, edit, signal),
      () => {
        if (leaves) router.back();
        toast(edit.kind === "delete" ? "Secret deleted" : "Secret saved. Deploy to apply it.");
      },
    );
  }
  return (
    <Read<Item[]>
      profile={profile}
      label="secrets"
      resource={`secrets/${app.id}/${environment?.id ?? "stored"}`}
      sample={() => {
        const metadata = { name: "db-password", updated_at_ms: Date.now() - 840000, generation: 3 };
        return generated
          ? [metadata]
          : [
              {
                ...metadata,
                access: { environments: { only: list.slice(0, 1).map((row) => row.id) } },
              },
              { ...metadata, name: "metrics-key", generation: 1, access: { environments: "all" } },
            ];
      }}
      load={async (client, signal) => {
        const result =
          environment === undefined
            ? await settle(
                client.GET("/api/v1/applications/{id}/secrets", {
                  params: { path: { id: app.id } },
                  signal,
                }),
              )
            : await settle(
                client.GET("/api/v1/environments/{id}/secrets", {
                  params: { path: { id: environment.id } },
                  signal,
                }),
              );
        if (!result.ok) throw resourceFailure(result.failure);
        return result.data.data;
      }}
    >
      {(items) => {
        if (selected === NEW)
          return write && !generated ? (
            <Value
              taken={items.map(({ name }) => name)}
              pending={pending}
              save={(name, value) => {
                change(
                  { kind: "value", name, value },
                  `Create ${name}?`,
                  "No environment can use it until you allow one.",
                  "Create",
                );
              }}
            />
          ) : (
            <Unavailable />
          );
        if (selected !== undefined) {
          const item = items.find((row) => row.name === selected);
          if (item === undefined) return <Unavailable />;
          const editable = write && item.deleting !== true;
          return (
            <>
              <Stack.Screen options={{ title: item.name }} />
              <Section>
                <Row title="Version" value={String(item.generation)} />
                <Row title="Updated" value={dateTime(item.updated_at_ms)} />
                {item.unavailable === true ? (
                  <Row
                    title="Value unavailable"
                    value="Lost"
                    tone="bad"
                    detail="piqueld can’t decrypt it. Replace the value."
                  />
                ) : null}
              </Section>
              {editable && "access" in item ? (
                <>
                  <AccessEditor
                    key={JSON.stringify(item.access)}
                    access={item.access}
                    list={list}
                    pending={pending}
                    save={(access) => {
                      change(
                        { kind: "access", secret: item, access },
                        `Change who can use ${item.name}?`,
                        `${describe(access)} can use it.`,
                        "Save",
                      );
                    }}
                  />
                  <Value
                    key={item.generation}
                    name={item.name}
                    pending={pending}
                    save={(name, value) => {
                      change(
                        { kind: "value", name, value, existing: item },
                        `Replace ${name}?`,
                        "The old value can’t be recovered.",
                        "Replace",
                      );
                    }}
                  />
                </>
              ) : null}
              {write ? (
                <Section>
                  {editable && !("access" in item) && environment !== undefined ? (
                    <Button
                      disabled={pending}
                      title="Generate a new value"
                      onPress={() => {
                        change(
                          { kind: "regenerate", secret: item, environment: environment.id },
                          `Regenerate ${item.name}?`,
                          "Update anything outside piqueld that uses the old value.",
                          "Regenerate",
                        );
                      }}
                    />
                  ) : null}
                  <Button
                    title="Delete secret"
                    destructive
                    disabled={pending}
                    onPress={() => {
                      change(
                        {
                          kind: "delete",
                          secret: item,
                          ...(environment === undefined ? {} : { environment: environment.id }),
                        },
                        `Delete ${item.name}?`,
                        "Remove it from the manifest first. This can’t be undone.",
                        "Delete",
                      );
                    }}
                  />
                </Section>
              ) : null}
            </>
          );
        }
        return (
          <>
            <HeaderItems
              items={[
                write && !generated
                  ? {
                      title: "Add secret",
                      icon: "plus",
                      run: () => {
                        open(NEW);
                      },
                    }
                  : null,
              ]}
            />
            {items.length === 0 ? (
              <Empty
                icon="key"
                title={generated ? "No generated secrets" : "No secrets"}
                detail={
                  generated
                    ? "Secrets the manifest asks piqueld to generate appear here after a deployment."
                    : "Store a password or key here, then name it in the manifest."
                }
              />
            ) : (
              <Section footer="Nobody can read a value back, piqueld only replaces it.">
                {items.map((row) => (
                  <Row
                    key={row.name}
                    title={row.name}
                    icon="key"
                    {...(row.deleting === true
                      ? { value: "Deleting", tone: "pending" as const }
                      : row.unavailable === true
                        ? { value: "Unavailable", tone: "bad" as const }
                        : {})}
                    detail={"access" in row ? describe(row.access) : "Generated"}
                    onPress={() => {
                      open(row.name);
                    }}
                  />
                ))}
              </Section>
            )}
          </>
        );
      }}
    </Read>
  );
}

/** The form for a new secret, or for a new value of the secret `name`. */
function Value({
  name,
  taken = [],
  pending,
  save,
}: {
  name?: string;
  taken?: string[];
  pending: boolean;
  save: (name: string, value: string) => void;
}) {
  const [draft, setName] = useState("");
  const [value, setValue] = useState("");
  const used = name ?? draft.trim();
  const duplicate = taken.includes(used);
  return (
    <>
      {name === undefined ? <Stack.Screen options={{ title: "New secret" }} /> : null}
      <Section
        footer={
          duplicate
            ? "Another secret has this name."
            : "Encrypted on the server. You won’t be able to read it back."
        }
      >
        {name === undefined ? (
          <Input label="Name" placeholder="db-password" value={draft} onChangeText={setName} />
        ) : null}
        <Input
          label={name === undefined ? "Value" : "New value"}
          placeholder={name === undefined ? "Value" : "Keep the current value"}
          secureTextEntry
          textContentType="none"
          editable={!pending}
          value={value}
          onChangeText={setValue}
        />
      </Section>
      {name !== undefined && value === "" ? null : (
        <Section>
          <Button
            primary
            title={name === undefined ? "Create secret" : "Replace value"}
            disabled={pending || duplicate || used === "" || value === ""}
            onPress={() => {
              save(used, value);
            }}
          />
        </Section>
      )}
    </>
  );
}

/** Which environments may mount a secret. */
function AccessEditor({
  access,
  list,
  pending,
  save,
}: {
  access: Access;
  list: { id: string; name: string }[];
  pending: boolean;
  save: (value: Access) => void;
}) {
  const [environments, set] = useState(access.environments);
  const [previews, allow] = useState(access.previews === true);
  const all = environments === "all";
  const ids = all ? list.map((env) => env.id) : environments.only;
  return (
    <>
      <Section
        title="Who can use it"
        footer={
          previews
            ? "Previews run code from other branches, which can read this secret."
            : all
              ? "Includes environments you add later."
              : "Deploying an environment that isn’t allowed fails."
        }
      >
        <Toggle
          title="Every environment"
          value={all}
          onChange={(on) => {
            set(on ? "all" : { only: [] });
          }}
        />
        {all
          ? null
          : list.map(({ id, name }) => (
              <Toggle
                key={id}
                title={name}
                value={ids.includes(id)}
                onChange={(on) => {
                  set({ only: on ? [...ids, id] : ids.filter((row) => row !== id) });
                }}
              />
            ))}
        <Toggle title="Previews" value={previews} onChange={allow} />
      </Section>
      {previews === (access.previews === true) &&
      JSON.stringify(environments) === JSON.stringify(access.environments) ? null : (
        <Section>
          <Button
            primary
            title="Save access"
            disabled={pending}
            onPress={() => {
              save({ environments, previews });
            }}
          />
        </Section>
      )}
    </>
  );
}
