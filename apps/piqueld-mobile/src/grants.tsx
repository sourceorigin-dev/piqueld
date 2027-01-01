import { settle, type Schemas } from "@piqueld/client";
import { router } from "expo-router";
import { useState } from "react";

import { useChange } from "./change.ts";
import { Menu } from "./filters.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { failure } from "./session.ts";
import { toast } from "./toast.tsx";
import { Button, Row, Section, Toggle, plural } from "./ui.tsx";

type List = Schemas["Grants"];
type Permission = Schemas["Permission"];

const apps: Partial<Record<Permission, string>> = {
  "apps:read": "See configuration, status and deployments",
  "apps:write": "Edit configuration and environments",
  "apps:deploy": "Deploy environments and previews",
  "apps:delete": "Delete applications, environments and previews",
  "previews:deploy": "Create and deploy previews, and read their logs",
  "previews:delete": "Delete previews",
  "logs:read": "Read runtime, build and job logs",
  "events:read": "Read history, diagnostics and analytics",
};
/** What an agent can’t hold. */
const peopleApps: Partial<Record<Permission, string>> = {
  "secrets:write": "Store and delete secret values",
  "apps:exec": "Run commands in containers, which can read secrets",
  admin: "Everything, including what later releases add",
};
const installation: Partial<Record<Permission, string>> = {
  "apps:create": "Create applications",
  "system:read": "See the daemon’s configuration, resources and volumes",
};
const peopleInstallation: Partial<Record<Permission, string>> = {
  "system:operate": "Update piqueld, restore backups and manage volumes",
  "accounts:manage": "Manage accounts with equal or less access",
  "audit:read": "Read everyone’s audit trail",
  "settings:manage": "Change daemon settings and connections",
  "telemetry:grant": "Give an environment every application’s telemetry",
  "notifications:manage": "Manage where notifications go",
};

function isPermission(key: string): key is Permission {
  return [apps, installation, peopleApps, peopleInstallation].some((group) =>
    Object.hasOwn(group, key),
  );
}

const EVERY = "All applications";
const INSTALLATION = "The installation";

/** Whether `permission` applies to the installation rather than to applications. */
function isGlobal(permission: Permission) {
  return permission in installation || permission in peopleInstallation;
}

/**
 * Grants by what they apply to, with the installation and all applications
 * first. An application this login can’t see is named by its ID.
 */
export function scopes(profile: ViewProfile, grants: List) {
  const found = new Map<string, Permission[]>([
    [INSTALLATION, []],
    [EVERY, []],
  ]);
  for (const { permission, applications } of grants) {
    const names =
      applications === undefined || applications === null
        ? [isGlobal(permission) ? INSTALLATION : EVERY]
        : applications.map((id) => profile.applications.find((app) => app.id === id)?.name ?? id);
    for (const name of names) found.set(name, [...(found.get(name) ?? []), permission]);
  }
  return [...found]
    .filter(([, permissions]) => permissions.length > 0)
    .map(([name, permissions]) => ({ name, permissions }));
}

/** Grants as text, a line for each thing they apply to. */
export function describe(profile: ViewProfile, grants: List) {
  return grants.length === 0
    ? "No access"
    : scopes(profile, grants)
        .map(({ name, permissions }) => `${name}: ${permissions.join(", ")}`)
        .join("\n");
}

/** Grants in a few words. */
export function summary(grants: List) {
  if (grants.length === 0) return "no access";
  if (grants.some((row) => row.permission === "admin" && !Array.isArray(row.applications)))
    return "administrator";
  const applications = new Set(grants.flatMap((row) => row.applications ?? []));
  if (grants.some((row) => !Array.isArray(row.applications) && !isGlobal(row.permission)))
    return "access to all applications";
  return applications.size === 0
    ? "access to the installation"
    : `access to ${plural(applications.size, "application")}`;
}

/** Grants in one order, to tell whether two lists allow the same. */
function canonical(grants: List) {
  return JSON.stringify(
    grants
      .flatMap(({ permission, applications }) =>
        (applications ?? ["*"]).map((id) => `${permission} ${id}`),
      )
      .sort(),
  );
}

interface Recipient {
  kind: "account" | "agent";
  id: string;
  label: string;
  grants: List;
}

/** The form that changes what an account or agent may do. */
export function Grants({ profile, recipient }: { profile: ViewProfile; recipient: Recipient }) {
  const [{ id, kind, label, grants: before }] = useState(recipient);
  const agent = kind === "agent";
  const [grants, update] = useState(before);
  const { pending, confirm } = useChange(profile);
  return (
    <>
      <GrantDraft profile={profile} agent={agent} grants={grants} update={update} />
      <Section footer="You may have to confirm with your passkey first.">
        <Button
          primary
          title="Save access"
          disabled={pending || canonical(grants) === canonical(before)}
          onPress={() => {
            confirm(
              `Change what ${label} can do?`,
              `${describe(profile, grants)}\n\nThis applies to its existing sessions too.`,
              "Save",
              true,
              async (client, _, __, signal) => {
                const result = await settle(client.GET("/api/v1/auth/directory", { signal }));
                if (!result.ok) throw failure(result.failure);
                const current = agent
                  ? result.data.credentials.find((row) => row.id === id && row.kind === "agent")
                  : result.data.users.find((row) => row.user.id === id);
                if (
                  current === undefined ||
                  canonical(current.grants ?? []) !== canonical(before) ||
                  ("user" in current ? current.user.username : current.name) !== label
                )
                  throw new Error(
                    "Someone else changed this access. Close the form and review it again.",
                  );
                const body: Schemas["Manage"] = agent
                  ? { action: "set_agent_grants", id, grants }
                  : { action: "set_grants", user_id: id, grants };
                const saved = await settle(client.POST("/api/v1/auth/manage", { body, signal }));
                if (!saved.ok) throw failure(saved.failure, body.action);
              },
              () => {
                router.back();
                toast(`Changed access for ${label}`);
              },
            );
          }}
        />
      </Section>
    </>
  );
}

/** Choose permissions, one scope at a time, for an account or a more limited agent. */
export function GrantDraft({
  profile,
  agent,
  grants,
  update,
}: {
  profile: ViewProfile;
  agent: boolean;
  grants: List;
  update: (grants: List) => void;
}) {
  const scoped = [EVERY, INSTALLATION, ...profile.applications.map(({ name }) => name)];
  const [scope, choose] = useState(
    () => scopes(profile, grants).find(({ name }) => scoped.includes(name))?.name ?? EVERY,
  );
  const application = profile.applications.find(({ name }) => name === scope);
  const choices = Object.entries(
    scope === INSTALLATION
      ? { ...installation, ...(agent ? {} : peopleInstallation) }
      : { ...apps, ...(agent ? {} : peopleApps) },
  );
  const unrestricted = (permission: Permission) =>
    grants.some((row) => row.permission === permission && !Array.isArray(row.applications));
  /** Take `permission`, or every one, away from the application `id`. */
  const without = (id: string, permission?: Permission) =>
    grants.flatMap((row) => {
      if (!Array.isArray(row.applications) || (permission ?? row.permission) !== row.permission)
        return [row];
      const rest = row.applications.filter((other) => other !== id);
      return rest.length === 0 ? [] : [{ ...row, applications: rest }];
    });
  function set(permission: Permission, allow: boolean) {
    if (allow)
      update([
        ...grants,
        application === undefined ? { permission } : { permission, applications: [application.id] },
      ]);
    else if (application === undefined)
      update(
        grants.filter((row) => row.permission !== permission || Array.isArray(row.applications)),
      );
    else update(without(application.id, permission));
  }
  return (
    <>
      <Section title="Access">
        {grants.length === 0 ? <Row title="None yet" /> : null}
        {scopes(profile, grants).map(({ name, permissions }) => (
          <Row
            key={name}
            title={name}
            detail={permissions.join(", ")}
            {...(scoped.includes(name)
              ? {
                  hint: "Shows its permissions below",
                  onPress: () => {
                    choose(name);
                  },
                }
              : {
                  value: "Remove",
                  hint: "Removes access to an application you can’t see",
                  onPress: () => {
                    update(without(name));
                  },
                })}
          />
        ))}
      </Section>
      <Section
        title="Permissions"
        footer={
          scope === EVERY
            ? "Includes applications added later."
            : scope === INSTALLATION
              ? "These apply to the whole server."
              : "Covers every environment and preview of the application."
        }
      >
        <Menu label="For" value={scope} choices={scoped} onChange={choose} />
        {choices.map(([permission, detail]) => {
          if (!isPermission(permission)) return null;
          const inherited = application !== undefined && unrestricted(permission);
          return (
            <Toggle
              key={permission}
              title={permission}
              detail={inherited ? "Already allowed for all applications" : detail}
              disabled={inherited}
              value={
                inherited ||
                (application === undefined
                  ? unrestricted(permission)
                  : grants.some(
                      (row) =>
                        row.permission === permission &&
                        row.applications?.includes(application.id) === true,
                    ))
              }
              onChange={(allow) => {
                set(permission, allow);
              }}
            />
          );
        })}
      </Section>
    </>
  );
}
