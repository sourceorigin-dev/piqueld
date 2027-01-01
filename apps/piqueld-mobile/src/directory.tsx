import { settle, type Schemas } from "@piqueld/client";
import type { ReactNode } from "react";
import { Alert } from "react-native";

import { Read } from "./browse.tsx";
import { useChange } from "./change.ts";
import type { ViewProfile } from "./profileScreen.tsx";
import { failure } from "./session.ts";
import { toast } from "./toast.tsx";
import type { IconName } from "./ui.tsx";

const now = Math.floor(Date.now() / 1000);
const sample: Schemas["Directory"] = {
  users: [
    {
      user: { id: "1", username: "ada", display_name: "Ada Reyes" },
      grants: [{ permission: "admin" }],
    },
    {
      user: { id: "2", username: "kai", display_name: "Kai Patel" },
      grants: [{ permission: "apps:deploy", applications: ["app-search"] }],
    },
  ],
  credentials: [
    { id: "mobile", user_id: "1", name: "piqueld-mobile", kind: "cli", last_used_at: now - 40 },
    {
      id: "ci",
      user_id: "2",
      kind: "agent",
      name: "Release assistant",
      last_used_at: now - 125,
      expires_at: now + 86400,
      grants: [{ permission: "apps:read", applications: ["app-search"] }],
    },
  ],
  passkeys: [{ id: "p", user_id: "1", name: "Phone" }],
  invitations: [
    {
      id: "example",
      issuer_id: "1",
      expires_at: now + 3600,
      grants: [{ permission: "apps:read" }],
    },
  ],
};

/** Reads every account this login can see, with its access. */
export function Directory({
  profile,
  children,
}: {
  profile: ViewProfile;
  children: (directory: Schemas["Directory"]) => ReactNode;
}) {
  return (
    <Read<Schemas["Directory"]>
      profile={profile}
      resource="directory"
      label="accounts"
      sample={() => sample}
      load={async (client, signal) => {
        const result = await settle(client.GET("/api/v1/auth/directory", { signal }));
        if (!result.ok) throw failure(result.failure);
        const data = result.data;
        if (![data.users, data.credentials, data.passkeys, data.invitations].every(Array.isArray))
          throw new Error("Missing account directory.");
        return data;
      }}
    >
      {children}
    </Read>
  );
}

/** Whether `user` is the account the profile is signed in to. */
export function isOwn(profile: ViewProfile, user: string) {
  return profile.origin === undefined ? user === "1" : profile.account.id === user;
}

const kinds: Record<string, { name: string; icon: IconName }> = {
  browser: { name: "Browser session", icon: "safari" },
  cli: { name: "CLI or app session", icon: "terminal" },
  token: { name: "API token", icon: "key" },
  agent: { name: "Agent", icon: "cpu" },
};

/** What a credential is called, and what kind it is. */
export function identify({ kind, name }: Pick<Schemas["CredentialView"], "kind" | "name">) {
  const known = kinds[kind] ?? { name: kind, icon: "key" };
  return { kind: known.name, icon: known.icon, title: name === "" ? known.name : name };
}

type Change = Extract<
  Schemas["Manage"],
  {
    action:
      | "update_user"
      | "revoke_credential"
      | "pause_agent"
      | "resume_agent"
      | "revoke_invitation"
      | "rename_passkey"
      | "remove_passkey"
      | "revoke_all"
      | "delete_user";
  }
>;

/** Changes to accounts and their access, each confirmed first. `done` runs once one is accepted. */
export function useAccounts(profile: ViewProfile) {
  const { pending, confirm, send, sample: example, identity } = useChange(profile);
  async function manage(
    body: Change,
    client: Parameters<Parameters<typeof send>[0]>[0],
    signal: AbortSignal,
  ) {
    const result = await settle(client.POST("/api/v1/auth/manage", { body, signal }));
    if (!result.ok) throw failure(result.failure);
  }
  function change({
    command,
    title,
    message,
    verb,
    destructive = true,
    done,
  }: {
    command: Change;
    title: string;
    message: string;
    verb: string;
    destructive?: boolean;
    done: string | (() => void);
  }) {
    if (!("cascade" in command) || example) {
      confirm(
        title,
        message,
        verb,
        destructive,
        (client, _, __, signal) => manage(command, client, signal),
        done,
      );
      return;
    }
    const run = (cascade: boolean) => () => {
      void send(
        (client, _, __, signal) => manage({ ...command, cascade }, client, signal),
        () => {
          if (typeof done === "string") toast(done);
          else done();
        },
      );
    };
    Alert.alert(title, `${message} Access it issued to others can end too.\n\n${identity}`, [
      { text: verb, style: "destructive", onPress: run(false) },
      { text: `${verb} with access it issued`, style: "destructive", onPress: run(true) },
      { text: "Cancel", style: "cancel" },
    ]);
  }
  /** Ask for a new name in place of `name`, and save it. */
  function rename(label: string, name: string, update: (value: string) => Change) {
    Alert.prompt(
      label,
      example ? identity : undefined,
      [
        { text: "Cancel", style: "cancel" },
        {
          text: "Save",
          onPress: (input) => {
            const value = input?.trim() ?? "";
            if (value !== "" && value !== name)
              void send(
                (client, _, __, signal) => manage(update(value), client, signal),
                () => {
                  toast(`Renamed to ${value}`);
                },
              );
          },
        },
      ],
      "plain-text",
      name,
    );
  }
  return { pending, change, rename };
}
