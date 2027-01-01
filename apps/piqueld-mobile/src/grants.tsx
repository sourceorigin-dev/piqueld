import { type Schemas } from "@piqueld/client";

import type { ViewProfile } from "./profileScreen.tsx";
import { plural } from "./ui.tsx";

type List = Schemas["Grants"];
type Permission = Schemas["Permission"];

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
