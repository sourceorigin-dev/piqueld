import { settle, type Client, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Alert } from "react-native";

import { Read } from "../../../browse.tsx";
import { useChange } from "../../../change.ts";
import { permitted } from "../../../commands.ts";
import { Search, Menu } from "../../../filters.tsx";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { failure, envelope } from "../../../session.ts";
import { Button, Row, Section } from "../../../ui.tsx";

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
const filters = ["All", "Changed", "Configured"] as const;
function Content({ profile }: { profile: ViewProfile }) {
  const [query, search] = useState("");
  const [filter, select] = useState<(typeof filters)[number]>("All");
  const [expanded, expand] = useState<string>();
  const { pending, confirm, sample } = useChange(profile);
  const manage = sample || permitted(profile, undefined, "settings:manage");
  function save(item: Setting, value: string | boolean | number | null | undefined) {
    const reset = value === undefined;
    const next = reset ? item.default : value;
    const kept = (value: unknown) =>
      typeof value === "number" && !(item.prunes === "history" && value === 0) ? value : Infinity;
    const prune = typeof item.prunes === "string" && kept(next) < kept(item.value);
    const verb = reset ? "Reset" : "Save";
    confirm(
      `${verb} ${item.label}?`,
      [
        item.key,
        `${display(item.value, item)} → ${display(next, item)}`,
        item.interrupts,
        prune ? `This can permanently delete ${item.prunes ?? ""}.` : null,
        item.applies === "on_restart" ? "Applies on restart." : "Applies immediately.",
      ]
        .filter(Boolean)
        .join("\n"),
      verb,
      prune || typeof item.interrupts === "string",
      async (client, current, _, signal) => {
        if (!permitted(current, undefined, "settings:manage"))
          throw new Error("You need settings:manage.");
        const latest = (await settings(client, signal)).find((row) => row.key === item.key);
        if (
          latest === undefined ||
          latest.value !== item.value ||
          latest.source !== item.source ||
          latest.default !== item.default ||
          latest.editable !== item.editable
        )
          throw new Error("The setting changed. Refresh before continuing.");
        const params = { path: { key: item.key } };
        const result = await settle(
          reset
            ? client.DELETE("/api/v1/system/settings/{key}", { params, signal })
            : client.PUT("/api/v1/system/settings/{key}", { params, signal, body: { value } }),
        );
        if (!result.ok) throw failure(result.failure);
        const saved = envelope(result.data);
        if (saved?.key !== item.key) throw new Error("Refresh to check the saved value.");
        return saved;
      },
      (saved) => {
        Alert.alert(saved.label, display(saved.value, saved));
      },
    );
  }
  function input(item: Setting) {
    const kind = item.kind;
    if (kind.type === "boolean" || kind.type === "choice")
      return (kind.type === "boolean" ? [true, false] : kind.values).map((value) => (
        <Button
          key={String(value)}
          title={display(value)}
          disabled={pending || value === item.value}
          onPress={() => {
            save(item, value);
          }}
        />
      ));
    const number = kind.type === "integer";
    return (
      <Button
        title="Change value"
        disabled={pending}
        onPress={() => {
          Alert.prompt(
            item.label,
            number
              ? `Minimum ${String(kind.minimum)}${typeof kind.maximum !== "number" ? "" : `, maximum ${String(kind.maximum)}`}`
              : item.description,
            [
              { text: "Cancel", style: "cancel" },
              {
                text: "Review",
                onPress: (value) => {
                  const raw = value?.trim() ?? "";
                  if (
                    number &&
                    (!/^\d+$/.test(raw) ||
                      !Number.isSafeInteger(Number(raw)) ||
                      Number(raw) < kind.minimum ||
                      (typeof kind.maximum === "number" && Number(raw) > kind.maximum))
                  ) {
                    Alert.alert("Enter a whole number in range");
                    return;
                  }
                  if (raw !== "") save(item, number ? Number(raw) : raw);
                },
              },
            ],
            "plain-text",
            item.value === null ? "" : display(item.value),
            number ? "number-pad" : "default",
          );
        }}
      />
    );
  }
  return (
    <>
      <Search label="Search settings" value={query} onChange={search} />
      <Menu label="Source" choices={filters} value={filter} onChange={select} />
      <Read<Setting[]>
        profile={profile}
        resource="settings"
        label="settings"
        sample={() => examples}
        load={settings}
      >
        {(items) => {
          const shown = items.filter(
            (item) =>
              (filter === "All" || item.source === filter.toLowerCase()) &&
              [item.section, item.key, item.label]
                .join(" ")
                .toLowerCase()
                .includes(query.trim().toLowerCase()),
          );
          if (shown.length === 0) return <Row title="No matching settings" />;
          return [...new Set(shown.map((item) => item.section))].map((section) => (
            <Section key={section} title={section}>
              {shown
                .filter((row) => row.section === section)
                .flatMap((item) => {
                  const open = item.key === expanded;
                  const edit = manage && item.editable === true && item.source !== "configured";
                  return [
                    <Row
                      key={item.key}
                      title={item.label}
                      value={display(item.value, item)}
                      detail={item.key}
                      expanded={open}
                      onPress={() => {
                        expand(open ? undefined : item.key);
                      }}
                    />,
                    ...(open
                      ? [
                          <Row
                            key="help"
                            title={item.description}
                            detail={[
                              `Default • ${display(item.default, item)}`,
                              item.source === "configured"
                                ? "Set in the host configuration"
                                : item.source === "changed"
                                  ? "Changed on this installation"
                                  : null,
                              item.needs,
                              item.applies === "on_restart" ? "Applies on restart" : null,
                            ]
                              .filter(Boolean)
                              .join("\n")}
                          />,
                          edit ? input(item) : null,
                          edit && item.kind.type === "integer" && item.kind.nullable ? (
                            <Button
                              key="limit"
                              title="Remove limit"
                              disabled={pending}
                              onPress={() => {
                                save(item, null);
                              }}
                            />
                          ) : null,
                          manage && item.source === "changed" ? (
                            <Button
                              key="reset"
                              title="Reset to default"
                              disabled={pending}
                              onPress={() => {
                                save(item, undefined);
                              }}
                            />
                          ) : null,
                        ]
                      : []),
                  ];
                })}
            </Section>
          ));
        }}
      </Read>
    </>
  );
}
