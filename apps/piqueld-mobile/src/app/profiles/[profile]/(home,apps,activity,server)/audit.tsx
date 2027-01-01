import { settle, type Schemas } from "@piqueld/client";
import { Stack, useLocalSearchParams } from "expo-router";
import { useState } from "react";
import { Alert } from "react-native";

import { useChange } from "@/change.ts";
import { permitted } from "@/commands.ts";
import { subject } from "@/eventHistory.ts";
import { HeaderItems } from "@/header.tsx";
import { List, usePages } from "@/list.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { envelope, failure } from "@/session.ts";
import { clock, day } from "@/time.ts";
import { toast } from "@/toast.tsx";
import { Empty, Row, Section, plural } from "@/ui.tsx";

type Event = Schemas["AuditEvent"];
const examples: Event[] = [
  {
    id: 49,
    username: "ada",
    credential_kind: "cli",
    credential_id: "mobile",
    action: "environment.deploy",
    outcome: "allowed",
    status: 202,
    created_at_ms: Date.now() - 40000,
    application_id: "app-billing",
    environment_id: "app-billing-staging",
  },
  {
    id: 48,
    username: "kai",
    credential_kind: "agent",
    credential_id: "ci",
    action: "environment.logs",
    outcome: "denied",
    status: 403,
    created_at_ms: Date.now() - 125000,
    permission: "logs:read",
    application_id: "app-search",
  },
  {
    id: 47,
    username: "ada",
    credential_kind: "browser",
    action: "application.apply",
    outcome: "failed",
    status: 409,
    created_at_ms: Date.now() - 315000,
  },
];
const outcomes = {
  All: undefined,
  Allowed: "allowed",
  Denied: "denied",
  Failed: "failed",
} as const;
type Filter = keyof typeof outcomes;

export default function Audit() {
  return <ProfileScreen bare content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { credential } = useLocalSearchParams<{ credential?: string }>();
  const [filter, select] = useState<Filter>("All");
  const [query, search] = useState("");
  const { pending, send, sample } = useChange(profile);
  const outcome = outcomes[filter];
  const term = query.trim().toLowerCase();
  const pages = usePages<Event>({
    profile,
    resource: JSON.stringify(["audit", credential, filter]),
    sample: () =>
      examples.filter(
        (event) =>
          (outcome === undefined || event.outcome === outcome) &&
          (credential === undefined || event.credential_id === credential),
      ),
    load: async (client, signal, cursor) => {
      const result = await settle(
        client.GET("/api/v1/audit", {
          signal,
          params: {
            query: {
              limit: 50,
              ...(credential === undefined ? {} : { credential_id: credential }),
              ...(outcome === undefined ? {} : { outcome }),
              ...(cursor === undefined ? {} : { cursor }),
            },
          },
        }),
      );
      if (!result.ok) throw failure(result.failure);
      const page = envelope(result.data);
      if (!Array.isArray(page?.items)) throw new Error("Missing audit entries.");
      return { items: page.items, next: page.next_cursor };
    },
  });
  /** Ask the daemon to check that no recorded request was changed or removed. */
  const verify = () => {
    const report = ({ checked, broken_at }: Schemas["AuditVerification"]) => {
      const count = plural(checked, "request");
      if (typeof broken_at === "number")
        Alert.alert(
          "The audit trail was changed",
          `The record breaks at request #${String(broken_at)}, after checking ${count}.`,
        );
      else toast(`${count} checked, none changed`);
    };
    if (sample) report({ checked: 49 });
    else
      void send(async (client, _, __, signal) => {
        const result = await settle(client.GET("/api/v1/audit/verify", { signal }));
        if (!result.ok) throw failure(result.failure);
        const data = envelope(result.data);
        if (typeof data?.checked !== "number") throw new Error("No verification result.");
        return data;
      }, report);
  };
  return (
    <>
      <Stack.SearchBar
        placeholder="Find a request"
        placement="integratedButton"
        autoCapitalize="none"
        onChangeText={({ nativeEvent }) => {
          search(nativeEvent.text);
        }}
      />
      <HeaderItems
        items={[
          sample || permitted(profile, undefined, "audit:read")
            ? {
                title: "Verify the trail",
                icon: "checkmark.shield",
                disabled: pending,
                run: verify,
              }
            : null,
          {
            title: "Filter by outcome",
            icon:
              filter === "All"
                ? "line.3.horizontal.decrease"
                : "line.3.horizontal.decrease.circle.fill",
            items: (Object.keys(outcomes) as Filter[]).map((title) => ({
              title,
              on: title === filter,
              run: () => {
                select(title);
              },
            })),
          },
        ]}
      />
      <List
        pages={pages}
        label="requests"
        rowKey={({ id }) => String(id)}
        group={({ created_at_ms }) => day(created_at_ms)}
        matches={
          term === "" ? undefined : (event) => JSON.stringify(event).toLowerCase().includes(term)
        }
        empty={<Empty icon="list.bullet.rectangle" title="No matching requests" />}
        header={
          credential === undefined ? undefined : (
            <Section>
              <Row title="Made with" code detail={credential} />
            </Section>
          )
        }
        row={(event) => <Request profile={profile} event={event} />}
      />
    </>
  );
}

/** One request, which opens in place to everything recorded about it. */
function Request({ profile, event }: { profile: ViewProfile; event: Event }) {
  const [open, toggle] = useState(false);
  const who =
    event.username ??
    event.user_id ??
    (event.operator !== undefined && event.operator !== null ? "Host operator" : "Unknown");
  const target =
    typeof event.application_id === "string"
      ? subject(profile, event.application_id, event.environment_id)
      : null;
  return (
    <Row
      title={event.action}
      value={event.outcome.charAt(0).toUpperCase() + event.outcome.slice(1)}
      tone={event.outcome === "allowed" ? "ok" : event.outcome === "failed" ? "warn" : "bad"}
      expanded={open}
      onPress={() => {
        toggle(!open);
      }}
      detail={[
        [who, event.credential_kind, clock(event.created_at_ms)].filter(Boolean).join(", "),
        target,
        ...(open
          ? [
              `Status ${String(event.status)}, request #${String(event.id)}`,
              event.permission,
              event.tool,
              event.peer,
              event.credential_id,
              event.request_id,
            ]
          : []),
      ]
        .filter(Boolean)
        .join("\n")}
    />
  );
}
