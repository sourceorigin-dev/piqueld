import { settle, type Schemas } from "@piqueld/client";
import { useLocalSearchParams } from "expo-router";
import { useState } from "react";
import { Alert } from "react-native";

import { Read, useSelection, Unavailable } from "../../../browse.tsx";
import { useChange } from "../../../change.ts";
import { permitted } from "../../../commands.ts";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { changeSecret, type SecretChange } from "../../../secrets.ts";
import { resourceFailure } from "../../../session.ts";
import { Row, Section, Button } from "../../../ui.tsx";

type Stored = Schemas["StoredSecret"];
type Access = Stored["access"];
type Item = Stored | Schemas["SecretMetadata"];

export default function Secrets() {
  return <ProfileScreen content={Content} />;
}
function Content({ profile }: { profile: ViewProfile }) {
  const params = useLocalSearchParams<{ environment?: string }>();
  const { application, environment } = useSelection(profile);
  const { sample, pending, confirm } = useChange(profile);
  const [selected, select] = useState<string>();
  if (
    application === undefined ||
    (params.environment !== undefined && environment === undefined) ||
    environment?.kind?.type === "preview"
  )
    return <Unavailable />;
  const app = application;
  const generated = environment !== undefined;
  const write = sample || permitted(profile, app.id, "secrets:write");
  const location = [app.name, environment?.name].filter(Boolean).join(" / ");
  const list = app.environments.filter((env) => env.kind?.type !== "preview" && !env.delete_intent);
  const describe = ({ environments, previews }: Access) =>
    [
      environments === "all"
        ? "All environments"
        : environments.only.length === 0
          ? "No environments"
          : environments.only.map((id) => list.find((row) => row.id === id)?.name ?? id).join(", "),
      previews === true ? "Includes previews" : "No previews",
    ].join(" • ");
  function change(edit: SecretChange, message: string) {
    const name = edit.kind === "value" ? edit.name : edit.secret.name;
    const title =
      edit.kind === "delete"
        ? "Delete"
        : edit.kind === "regenerate"
          ? "Regenerate"
          : edit.kind === "access"
            ? "Change access"
            : edit.existing === undefined
              ? "Create"
              : "Replace";
    confirm(
      `${title} • ${name}?`,
      `${location}\n${message}\nRunning services keep their current version until redeployed.`,
      title,
      edit.kind === "delete" || edit.kind === "regenerate",
      (client, current, _, signal) => changeSecret(client, current, app, edit, signal),
      () => {
        select(undefined);
        Alert.alert("Secret updated", name);
      },
    );
  }
  function input(name: string, existing?: Stored) {
    if (sample) {
      Alert.alert("Sample only", "Connect a profile to enter a secret value.");
      return;
    }
    Alert.prompt(
      name,
      "Enter a single line of text. You won’t be able to read it back.",
      [
        { text: "Cancel", style: "cancel" },
        {
          text: "Review",
          onPress: (value) => {
            if (value === undefined || value === "") {
              Alert.alert("Enter a nonempty value");
              return;
            }
            change(
              { kind: "value", name, value, ...(existing === undefined ? {} : { existing }) },
              existing === undefined
                ? "No environment or preview can use it until you grant access."
                : describe(existing.access),
            );
          },
        },
      ],
      "secure-text",
    );
  }
  return (
    <Read<Item[]>
      profile={profile}
      sensitive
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
        const item = items.find((row) => row.name === selected);
        return (
          <>
            <Section
              title={location}
              footer="Values are write-only. Changes take effect on the next deployment."
            >
              {items.length === 0 ? (
                <Row title={generated ? "No generated secrets" : "No stored secrets"} />
              ) : null}
              {items.map((row) => (
                <Row
                  key={row.name}
                  title={row.name}
                  value={`v${String(row.generation)}`}
                  detail={
                    row.deleting === true
                      ? "Deleting"
                      : row.unavailable === true
                        ? "Value unavailable"
                        : "access" in row
                          ? describe(row.access)
                          : "Generated"
                  }
                  expanded={selected === row.name}
                  onPress={() => {
                    select(selected === row.name ? undefined : row.name);
                  }}
                />
              ))}
              {write && !generated ? (
                <Button
                  disabled={pending}
                  title="Add stored secret"
                  onPress={() => {
                    Alert.prompt("New secret", "Choose a name.", [
                      { text: "Cancel", style: "cancel" },
                      {
                        text: "Continue",
                        onPress: (value) => {
                          const name = value?.trim() ?? "";
                          if (name === "" || items.some((row) => row.name === name)) {
                            Alert.alert("Choose a new name");
                            return;
                          }
                          input(name);
                        },
                      },
                    ]);
                  }}
                />
              ) : null}
            </Section>
            {item === undefined ? null : (
              <>
                <Section title={item.name}>
                  <Row title="Updated" detail={new Date(item.updated_at_ms).toLocaleString()} />
                  {write && item.deleting !== true ? (
                    "access" in item ? (
                      <Button
                        disabled={pending}
                        title="Replace value"
                        onPress={() => {
                          input(item.name, item);
                        }}
                      />
                    ) : environment !== undefined ? (
                      <Button
                        disabled={pending}
                        title="Regenerate"
                        onPress={() => {
                          change(
                            { kind: "regenerate", secret: item, environment: environment.id },
                            "Generate a new value. Update any external systems that depend on the old one.",
                          );
                        }}
                      />
                    ) : null
                  ) : null}
                </Section>
                {write && "access" in item && item.deleting !== true ? (
                  <AccessEditor
                    key={JSON.stringify([item.name, item.access])}
                    access={item.access}
                    list={list}
                    pending={pending}
                    save={(access) => {
                      change({ kind: "access", secret: item, access }, describe(access));
                    }}
                  />
                ) : null}
                {write ? (
                  <Section>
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
                          "This removes the secret permanently. Remove references before deleting.",
                        );
                      }}
                    />
                  </Section>
                ) : null}
              </>
            )}
          </>
        );
      }}
    </Read>
  );
}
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
  function choice(title: string, enabled: boolean, onPress: () => void) {
    return (
      <Row
        key={title}
        title={title}
        icon={enabled ? "checkmark.circle.fill" : "circle"}
        value={enabled ? "Allowed" : "Off"}
        onPress={onPress}
      />
    );
  }
  return (
    <Section
      title="Mount access"
      footer="All environments includes future ones. Previews run code from other branches."
    >
      {choice("All environments", all, () => {
        set(all ? { only: [] } : "all");
      })}
      {list.map(({ id, name }) =>
        choice(name, ids.includes(id), () => {
          set({ only: ids.includes(id) ? ids.filter((row) => row !== id) : [...ids, id] });
        }),
      )}
      {choice("Previews", previews, () => {
        allow(!previews);
      })}
      <Button
        title="Review access"
        disabled={
          pending ||
          (previews === (access.previews === true) &&
            JSON.stringify(environments) === JSON.stringify(access.environments))
        }
        onPress={() => {
          save({ environments, previews });
        }}
      />
    </Section>
  );
}
