import { settle, type Schemas } from "@piqueld/client";
import { useLocalSearchParams } from "expo-router";
import { useState } from "react";

import { Read } from "../../../browse.tsx";
import { permitted } from "../../../commands.ts";
import { Menu, Search } from "../../../filters.tsx";
import { usePages } from "../../../history.tsx";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { failure, envelope } from "../../../session.ts";
import { Button, Row, Section } from "../../../ui.tsx";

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
export default function Audit() {
  return <ProfileScreen content={Content} />;
}
function Content({ profile }: { profile: ViewProfile }) {
  const { credential } = useLocalSearchParams<{ credential?: string }>();
  const [filter, select] = useState<keyof typeof outcomes>("All");
  const [query, search] = useState("");
  const [expanded, expand] = useState<number>();
  const [verify, setVerify] = useState(false);
  const pages = usePages<string>("requests", profile);
  const outcome = outcomes[filter];
  const { cursor } = pages;
  return (
    <>
      {credential === undefined ? null : <Row title="Credential" detail={credential} />}
      <Search label="Search this page" value={query} onChange={search} />
      <Menu
        label="Outcome"
        choices={["All", "Allowed", "Denied", "Failed"] as const}
        value={filter}
        onChange={(choice) => {
          pages.reset();
          select(choice);
        }}
      />
      {pages.newer}
      <Read<{ items: Event[]; next_cursor?: string | null }>
        profile={profile}
        sensitive
        resource={JSON.stringify(["audit", credential, filter, cursor])}
        label="audit trail"
        sample={() => ({
          items: examples.filter(
            (event) =>
              (outcome === undefined || event.outcome === outcome) &&
              (credential === undefined || event.credential_id === credential),
          ),
        })}
        load={async (client, signal) => {
          const result = await settle(
            client.GET("/api/v1/audit", {
              signal,
              params: {
                query: {
                  limit: 25,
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
          return page;
        }}
      >
        {(page) => {
          const shown = page.items.filter((item) =>
            JSON.stringify(item).toLowerCase().includes(query.trim().toLowerCase()),
          );
          return (
            <>
              <Section plain>
                {shown.length === 0 ? <Row title="No matching requests" /> : null}
                {shown.map((event) => {
                  const app = profile.applications.find((row) => row.id === event.application_id);
                  const env = app?.environments.find((row) => row.id === event.environment_id);
                  const open = expanded === event.id;
                  const who =
                    event.username ??
                    event.user_id ??
                    (event.operator !== undefined && event.operator !== null
                      ? "Host operator"
                      : "Unknown");
                  return (
                    <Row
                      key={event.id}
                      title={event.action}
                      value={event.outcome}
                      tone={
                        event.outcome === "allowed"
                          ? "ok"
                          : event.outcome === "failed"
                            ? "warn"
                            : "bad"
                      }
                      expanded={open}
                      onPress={() => {
                        expand(open ? undefined : event.id);
                      }}
                      detail={[
                        [who, event.credential_kind].filter(Boolean).join(" • "),
                        new Date(event.created_at_ms).toLocaleString(),
                        ...(open
                          ? [
                              `HTTP ${String(event.status)} • #${String(event.id)}`,
                              app?.name ?? event.application_id,
                              env?.name ?? event.environment_id,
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
                })}
              </Section>
              {pages.older(page.next_cursor)}
            </>
          );
        }}
      </Read>
      {profile.origin === undefined || permitted(profile, undefined, "audit:read") ? (
        <Section>
          <Button
            title={verify ? "Hide verification" : "Verify audit trail"}
            onPress={() => {
              setVerify(!verify);
            }}
          />
          {verify ? (
            <Read<Schemas["AuditVerification"]>
              sensitive
              profile={profile}
              resource="audit/verify"
              label="verification"
              sample={() => ({ checked: 49 })}
              load={async (client, signal) => {
                const result = await settle(client.GET("/api/v1/audit/verify", { signal }));
                if (!result.ok) throw failure(result.failure);
                const data = envelope(result.data);
                if (typeof data?.checked !== "number") throw new Error("No verification result.");
                return data;
              }}
            >
              {(result) => (
                <Row
                  title={`${String(result.checked)} requests checked`}
                  tone={typeof result.broken_at === "number" ? "bad" : "ok"}
                  value={
                    typeof result.broken_at === "number"
                      ? `Broken at #${String(result.broken_at)}`
                      : "Intact"
                  }
                />
              )}
            </Read>
          ) : null}
        </Section>
      ) : null}
    </>
  );
}
