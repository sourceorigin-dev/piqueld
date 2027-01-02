import { settle, type Client, type Schemas } from "@piqueld/client";
import { Stack } from "expo-router";
import { useState } from "react";

import { Read, Unavailable, useItem } from "@/browse.tsx";
import { useChange } from "@/change.ts";
import { permitted } from "@/commands.ts";
import { Menu } from "@/filters.tsx";
import { HeaderItems } from "@/header.tsx";
import { profiles, ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { failure, envelope } from "@/session.ts";
import { toast } from "@/toast.tsx";
import { Input, Button, Empty, Headline, Row, Section, Toggle } from "@/ui.tsx";

type Setting = Schemas["Setting"];
const examples: Setting[] = [
  {
    key: "retention.event_days",
    section: "History",
    label: "Application events (days)",
    value: 30,
    default: 90,
    source: "changed",
    editable: true,
    kind: { type: "integer", minimum: 1, nullable: false },
    prunes: "history",
    description: "How long to keep application events.",
  },
  {
    key: "retention.audit_days",
    section: "History",
    label: "Audit trail (days)",
    value: 90,
    default: 90,
    source: "default",
    editable: true,
    kind: { type: "integer", minimum: 1, nullable: false },
    prunes: "history",
    description: "How long to keep audit records.",
  },
  {
    key: "ingress.public",
    section: "Ingress",
    label: "Public traffic",
    value: true,
    default: false,
    source: "configured",
    editable: false,
    kind: { type: "boolean" },
    description: "Accept requests on public routes.",
  },
];
async function settings(client: Client, signal: AbortSignal) {
  const result = await settle(client.GET("/api/v1/system/settings", { signal }));
  if (!result.ok) throw failure(result.failure);
  const items = result.data.data;
  if (!Array.isArray(items)) throw new Error("Missing daemon settings.");
  return items.filter((item) => !/^(notifications?|relay)\./.test(item.key));
}
function display(value: unknown, item?: Setting) {
  if (value === 0 && item?.prunes === "history") return "0 (forever)";
  if (value === null) return "No limit";
  if (typeof value === "boolean") return value ? "On" : "Off";
  return typeof value === "number" || typeof value === "string" ? String(value) : "Unknown";
}

export default function Settings() {
  return <ProfileScreen content={Content} />;
}

const filters = { All: undefined, Changed: "changed", "Set by the host": "configured" } as const;
type Filter = keyof typeof filters;

function Content({ profile }: { profile: ViewProfile }) {
  const { item, open } = useItem();
  const [query, search] = useState("");
  const [filter, select] = useState<Filter>("All");
  const source = filters[filter];
  const term = query.trim().toLowerCase();
  return (
    <>
      {item !== undefined ? null : (
        <>
          <Stack.SearchBar
            placeholder="Find a setting"
            placement="integratedButton"
            autoCapitalize="none"
            onChangeText={({ nativeEvent }) => {
              search(nativeEvent.text);
            }}
          />
          <HeaderItems
            items={[
              {
                title: "Filter settings",
                icon:
                  filter === "All"
                    ? "line.3.horizontal.decrease"
                    : "line.3.horizontal.decrease.circle.fill",
                items: (Object.keys(filters) as Filter[]).map((title) => ({
                  title,
                  on: title === filter,
                  run: () => {
                    select(title);
                  },
                })),
              },
            ]}
          />
        </>
      )}
      <Read<Setting[]>
        profile={profile}
        resource="settings"
        label="settings"
        sample={() => examples}
        load={settings}
      >
        {(items, latest) => {
          if (item !== undefined) {
            const selected = ({ key }: Setting) => key === item;
            const setting = items.find(selected);
            return setting === undefined ? (
              <Unavailable />
            ) : (
              <Editor
                key={JSON.stringify(setting.value)}
                profile={profile}
                setting={setting}
                stale={!matches(setting, latest.find(selected))}
              />
            );
          }
          const shown = items.filter(
            (row) =>
              (source === undefined || row.source === source) &&
              [row.section, row.key, row.label, row.description]
                .join(" ")
                .toLowerCase()
                .includes(term),
          );
          if (shown.length === 0)
            return <Empty icon="slider.horizontal.3" title="No matching settings" />;
          return [...Map.groupBy(shown, ({ section }) => section)].map(([section, rows]) => (
            <Section key={section} title={section}>
              {rows.map((row) => (
                <Row
                  key={row.key}
                  title={row.label}
                  value={display(row.value, row)}
                  {...(row.source === "changed" ? { detail: "Changed" } : {})}
                  onPress={() => {
                    open(row.key);
                  }}
                />
              ))}
            </Section>
          ));
        }}
      </Read>
    </>
  );
}

function matches(setting: Setting, latest: Setting | undefined) {
  return (
    latest !== undefined &&
    latest.value === setting.value &&
    latest.source === setting.source &&
    latest.default === setting.default &&
    latest.editable === setting.editable
  );
}

/** One setting: what it does, where its value comes from, and a control that fits its kind. */
function Editor({
  profile,
  setting,
  stale,
}: {
  profile: ViewProfile;
  setting: Setting;
  stale: boolean;
}) {
  const { kind } = setting;
  const configured = setting.source === "configured";

  const written =
    typeof setting.value === "number" || typeof setting.value === "string"
      ? String(setting.value)
      : "";
  const [draft, edit] = useState(written);
  const { pending, confirm, sample } = useChange(profile, draft !== written);
  const manage = sample || permitted(profile, undefined, "settings:manage");
  const editable = manage && setting.editable === true && !configured;
  const raw = draft.trim();
  const number = Number(raw);
  const valid =
    kind.type === "integer"
      ? /^\d+$/.test(raw) &&
        Number.isSafeInteger(number) &&
        number >= kind.minimum &&
        (typeof kind.maximum !== "number" || number <= kind.maximum)
      : raw !== "";
  const unchanged = raw === written;
  function save(value: string | boolean | number | null | undefined) {
    const reset = value === undefined;
    const next = reset ? setting.default : value;
    const kept = (amount: unknown) =>
      typeof amount === "number" && !(setting.prunes === "history" && amount === 0)
        ? amount
        : Infinity;
    const prune = typeof setting.prunes === "string" && kept(next) < kept(setting.value);
    confirm(
      `${reset ? "Reset" : "Change"} ${setting.label}?`,
      [
        `${display(setting.value, setting)} → ${display(next, setting)}`,
        setting.interrupts,
        prune ? `This can permanently delete ${setting.prunes ?? ""}.` : null,
        setting.applies === "on_restart" ? "Applies when piqueld restarts." : null,
      ]
        .filter(Boolean)
        .join("\n"),
      reset ? "Reset" : "Save",
      prune || typeof setting.interrupts === "string",
      async (client, current, _, signal) => {
        if (!permitted(current, undefined, "settings:manage"))
          throw new Error("You need settings:manage.");
        const latest = (await settings(client, signal)).find((row) => row.key === setting.key);
        if (!matches(setting, latest))
          throw new Error("The setting changed. Go back and reopen it to review the saved value.");
        const params = { path: { key: setting.key } };
        const result = await settle(
          reset
            ? client.DELETE("/api/v1/system/settings/{key}", { params, signal })
            : client.PUT("/api/v1/system/settings/{key}", { params, signal, body: { value } }),
        );
        if (!result.ok) throw failure(result.failure);
        const saved = envelope(result.data);
        if (saved?.key !== setting.key) throw new Error("Refresh to check the saved value.");
        return saved;
      },
      (saved) => {
        if (profile.origin !== undefined) {
          const { queryKey } = profiles.read(profile, "settings", settings);
          profiles.queries.setQueryData(queryKey, (items) =>
            items?.map((row) => (row.key === saved.key ? saved : row)),
          );
        }
        edit(written);
        toast(`${saved.label} is now ${display(saved.value, saved)}`);
      },
    );
  }
  return (
    <>
      <Stack.Screen options={{ title: setting.section }} />
      <Headline
        title={setting.label}
        detail={setting.description}
        tone={setting.source === "changed" ? "ok" : "muted"}
      />
      {stale && (
        <Section>
          <Row
            title="The setting changed"
            detail="Go back and reopen it to review the saved value."
          />
        </Section>
      )}
      <Section
        {...(configured
          ? { footer: "Set in the host configuration, which takes precedence." }
          : typeof setting.needs === "string"
            ? { footer: setting.needs }
            : kind.type === "integer"
              ? {
                  footer:
                    typeof kind.maximum === "number"
                      ? `From ${kind.minimum.toLocaleString()} to ${kind.maximum.toLocaleString()}.`
                      : `At least ${kind.minimum.toLocaleString()}.`,
                }
              : {})}
      >
        {!editable ? (
          <Row title="Value" value={display(setting.value, setting)} />
        ) : kind.type === "boolean" ? (
          <Toggle
            title={setting.label}
            value={setting.value === true}
            disabled={pending || stale}
            onChange={save}
          />
        ) : kind.type === "choice" ? (
          <Menu
            label="Value"
            choices={kind.values}
            value={display(setting.value, setting)}
            onChange={(value) => {
              if (value !== setting.value) save(value);
            }}
          />
        ) : (
          <Input
            label="Value"
            placeholder={display(setting.default, setting)}
            keyboardType={kind.type === "integer" ? "number-pad" : "default"}
            editable={!pending}
            value={draft}
            onChangeText={edit}
          />
        )}
        <Row title="Default" value={display(setting.default, setting)} />
        <Row title="Name" code detail={setting.key} />
      </Section>
      {editable && !unchanged && kind.type !== "boolean" && kind.type !== "choice" ? (
        <Section>
          <Button
            primary
            title="Save"
            disabled={pending || stale || !valid}
            onPress={() => {
              save(kind.type === "integer" ? number : raw);
            }}
          />
        </Section>
      ) : null}
      {editable ? (
        <Section>
          {kind.type === "integer" && kind.nullable && setting.value !== null ? (
            <Button
              title="Remove limit"
              disabled={pending || stale}
              onPress={() => {
                save(null);
              }}
            />
          ) : null}
          {setting.source === "changed" ? (
            <Button
              title="Reset to default"
              disabled={pending || stale}
              onPress={() => {
                save(undefined);
              }}
            />
          ) : null}
        </Section>
      ) : null}
    </>
  );
}
