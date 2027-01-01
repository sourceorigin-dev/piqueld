import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Alert } from "react-native";

import { useChange } from "./change.ts";
import { DashboardLinks } from "./dashboard.tsx";
import { Menu } from "./filters.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { failure } from "./session.ts";
import { Button, Row, Section } from "./ui.tsx";

export interface Recipient {
  kind: "account" | "agent";
  id: string;
  label: string;
  grants: Schemas["Grants"];
}

type Permission = Schemas["Permission"];
const apps: Permission[] = [
  "apps:read",
  "apps:write",
  "apps:deploy",
  "apps:delete",
  "logs:read",
  "events:read",
  "previews:deploy",
  "previews:delete",
];
const global: Permission[] = ["apps:create", "system:read"];

export function Grants({
  profile,
  recipient,
  close,
  describe,
}: {
  profile: ViewProfile;
  recipient: Recipient;
  close: () => void;
  describe: (grants: Schemas["Grants"]) => string;
}) {
  const { id, kind, label, grants: before } = recipient;
  const agent = kind === "agent";
  const [grants, update] = useState(before);
  const { pending, confirm } = useChange(profile);
  const changed = JSON.stringify(grants) !== JSON.stringify(before);
  function review() {
    confirm(
      "Replace grants?",
      `${label}\n\nCurrent\n${before.length === 0 ? "No grants" : describe(before)}\n\nAfter saving\n${grants.length === 0 ? "No grants" : describe(grants)}\n\nExisting sessions are affected.`,
      "Replace",
      true,
      async (client, _, __, signal) => {
        const result = await settle(client.GET("/api/v1/auth/directory", { signal }));
        if (!result.ok) throw failure(result.failure);
        const current = agent
          ? result.data.credentials.find((row) => row.id === id && row.kind === "agent")
          : result.data.users.find((row) => row.user.id === id);
        if (
          current === undefined ||
          JSON.stringify(current.grants) !== JSON.stringify(before) ||
          ("user" in current ? current.user.username : current.name) !== label
        )
          throw new Error(
            "The directory changed. Close this editor and review the current grants.",
          );
        const body: Schemas["Manage"] = agent
          ? { action: "set_agent_grants", id, grants }
          : { action: "set_grants", user_id: id, grants };
        const saved = await settle(client.POST("/api/v1/auth/manage", { body, signal }));
        if (!saved.ok) throw failure(saved.failure, body.action);
      },
      () => {
        Alert.alert("Grants updated", label);
        close();
      },
    );
  }
  const path = "/dashboard/" + (agent ? "agents/" : "accounts/") + encodeURIComponent(id);
  return (
    <>
      <GrantDraft
        profile={profile}
        agent={agent}
        label={label}
        grants={grants}
        update={update}
        pending={pending}
      />
      <Section footer="Some changes require a recent passkey sign-in. Confirm if prompted, then review and submit again.">
        <Button title="Review changes" disabled={pending || !changed} onPress={review} />
        <Button title="Cancel" disabled={pending} onPress={close} />
      </Section>
      <DashboardLinks
        profile={profile}
        links={{ "Edit in dashboard": path + (agent ? "?tab=access" : "?tab=profile") }}
      />
    </>
  );
}

export function GrantDraft({
  profile,
  agent,
  label,
  grants,
  update,
  pending,
}: {
  profile: ViewProfile;
  agent: boolean;
  label: string;
  grants: Schemas["Grants"];
  update: (grants: Schemas["Grants"]) => void;
  pending: boolean;
}) {
  const [scope, setScope] = useState("Choose scope");
  const [permission, setPermission] = useState<Permission>("apps:read");
  const application = profile.applications.find((row) => row.name === scope);
  const every = scope === "All applications";
  const installation = scope === "Installation";
  const permissions: Permission[] = installation
    ? agent
      ? global
      : [
          ...global,
          "system:operate",
          "accounts:manage",
          "audit:read",
          "settings:manage",
          "telemetry:grant",
        ]
    : agent
      ? apps
      : [...apps, "apps:exec", "secrets:write", "admin"];
  const duplicate = grants.some(
    (row) =>
      row.permission === permission &&
      (!Array.isArray(row.applications) ||
        (application !== undefined && row.applications.includes(application.id))),
  );
  return (
    <>
      <Section
        title={label}
        footer="Tap a grant to remove it from this draft. Review all changes before saving."
      >
        {grants.length === 0 ? <Row title="No grants" /> : null}
        {grants.map((grant, index) => (
          <Row
            key={JSON.stringify([index, grant])}
            icon="minus.circle"
            title={grant.permission}
            detail={
              grant.applications
                ?.map((key) => profile.applications.find((row) => row.id === key)?.name ?? key)
                .join(", ") ?? "Unrestricted scope"
            }
            hint="Removes this grant from the draft"
            onPress={() => {
              update(grants.filter((row) => row !== grant));
            }}
          />
        ))}
      </Section>
      <Section
        title="Add a grant"
        footer={
          permission === "admin" && every
            ? "Unrestricted admin includes every installation permission, including future permissions."
            : every
              ? "Includes applications added later."
              : "Application grants cover every environment and preview of that application."
        }
      >
        <Menu
          label="Grant scope"
          value={scope}
          choices={[
            "Choose scope",
            "Installation",
            "All applications",
            ...profile.applications.map((row) => row.name),
          ]}
          onChange={(value) => {
            setScope(value);
            setPermission(value === "Installation" ? "system:read" : "apps:read");
          }}
        />
        <Menu
          label="Permission"
          choices={permissions}
          value={permission}
          onChange={setPermission}
        />
        <Button
          title={duplicate ? "Already granted" : "Add to draft"}
          disabled={pending || duplicate || (!installation && !every && application === undefined)}
          onPress={() => {
            update([
              ...grants,
              application === undefined
                ? { permission }
                : { permission, applications: [application.id] },
            ]);
          }}
        />
      </Section>
    </>
  );
}
