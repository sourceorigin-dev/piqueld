import { CreateAccess, type Access } from "../../../access.tsx";
import { Grants, type Recipient } from "../../../grants.tsx";
import { permitted } from "../../../commands.ts";
import { DashboardLink } from "../../../dashboard.tsx";
import { settle, type Schemas } from "@piqueld/client";
import { router } from "expo-router";
import { useState } from "react";
import { Alert } from "react-native";

import { Read } from "../../../browse.tsx";
import { useChange } from "../../../change.ts";
import { Search, Menu } from "../../../filters.tsx";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { failure } from "../../../session.ts";
import { Button, Row, Section } from "../../../ui.tsx";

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
const tabs = ["People", "Agents", "Pending"] as const;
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

export default function Accounts() {
  return <ProfileScreen content={Content} />;
}
function Content({ profile }: { profile: ViewProfile }) {
  const [creating, create] = useState<Access>();
  const [recipient, edit] = useState<Recipient>();
  const manage = profile.origin === undefined || permitted(profile, undefined, "accounts:manage");
  const [query, search] = useState("");
  const [tab, setTab] = useState<(typeof tabs)[number]>("People");
  const [selected, select] = useState<string>();
  const [opened, toggle] = useState<string>();
  const { pending, confirm } = useChange(profile);
  const matches = (...parts: string[]) =>
    parts.join(" ").toLowerCase().includes(query.trim().toLowerCase());
  function access(grants: Schemas["Grants"]) {
    return grants
      .map((grant) =>
        [
          grant.permission,
          grant.applications
            ?.map((id) => profile.applications.find((app) => app.id === id)?.name ?? id)
            .join(", "),
        ]
          .filter(Boolean)
          .join(" • "),
      )
      .join("\n");
  }
  function change(
    command: Change,
    verb: string,
    target: string,
    warning: string,
    destructive = true,
  ) {
    function review(body: Change) {
      const scope =
        "cascade" in body
          ? body.cascade
            ? "Also revokes access issued through it, potentially including other accounts’ passkeys."
            : "Access issued through it stays valid."
          : "";
      confirm(
        `${verb}?`,
        [target, warning, scope].filter(Boolean).join("\n"),
        verb,
        destructive,
        async (client, _, __, signal) => {
          const result = await settle(client.POST("/api/v1/auth/manage", { body, signal }));
          if (!result.ok) throw failure(result.failure);
        },
        () => {
          select(undefined);
          toggle(undefined);
          Alert.alert("Directory updated", target);
        },
      );
    }

    if ("cascade" in command)
      Alert.alert(verb, target, [
        { text: "Cancel", style: "cancel" },
        {
          text: "Only this access",
          onPress: () => {
            review(command);
          },
        },
        {
          text: "Also revoke what it issued",
          style: "destructive",
          onPress: () => {
            review({ ...command, cascade: true });
          },
        },
      ]);
    else review(command);
  }
  function rename(label: string, name: string, update: (value: string) => Change) {
    Alert.prompt(
      label,
      undefined,
      [
        { text: "Cancel", style: "cancel" },
        {
          text: "Review",
          onPress: (input) => {
            const value = input?.trim() ?? "";
            if (value !== "" && value !== name)
              change(update(value), "Save", label, `${name} → ${value}`, false);
          },
        },
      ],
      "plain-text",
      name,
    );
  }
  function credential(item: Schemas["CredentialView"], username: string) {
    const agent = item.kind === "agent";
    const open = opened === item.id;
    const target = `${username} • ${item.name}\n${item.id}`;
    return (
      <Section key={item.id}>
        <Row
          title={item.name === "" ? item.kind : item.name}
          icon={agent ? "cpu" : "key"}
          value={agent ? (item.paused === true ? "Paused" : "Active") : item.kind}
          expanded={open}
          onPress={() => {
            toggle(open ? undefined : item.id);
          }}
          detail={`${username} • Last used ${new Date(item.last_used_at * 1000).toLocaleString()}`}
        />
        {open ? (
          <Row
            title={item.id}
            detail={[
              Array.isArray(item.grants) ? access(item.grants) : "Account permissions",
              typeof item.expires_at === "number"
                ? `Expires ${new Date(item.expires_at * 1000).toLocaleString()}`
                : null,
            ]
              .filter(Boolean)
              .join("\n")}
          />
        ) : null}
        {open ? (
          <Row
            title="View requests"
            icon="clock.arrow.circlepath"
            onPress={() => {
              router.push({
                pathname: "/profiles/[profile]/audit",
                params: { profile: profile.id, credential: item.id },
              });
            }}
          />
        ) : null}
        {open && agent && Array.isArray(item.grants) ? (
          <Button
            title="Edit agent grants"
            disabled={pending}
            onPress={() => {
              if (Array.isArray(item.grants))
                edit({ kind: "agent", id: item.id, label: item.name, grants: item.grants });
            }}
          />
        ) : null}
        {open && agent ? (
          <Button
            disabled={pending}
            title={item.paused === true ? "Resume agent" : "Pause agent"}
            onPress={() => {
              const paused = item.paused === true;
              change(
                { action: paused ? "resume_agent" : "pause_agent", id: item.id },
                paused ? "Resume agent" : "Pause agent",
                target,
                paused
                  ? "Restore access under the existing grants."
                  : "Block requests until resumed.",
                false,
              );
            }}
          />
        ) : null}
        {open ? (
          <Button
            disabled={pending}
            destructive
            title="Revoke access"
            onPress={() => {
              change(
                { action: "revoke_credential", id: item.id, cascade: false },
                "Revoke access",
                target,
                "This credential will stop working immediately.",
              );
            }}
          />
        ) : null}
      </Section>
    );
  }
  if (creating !== undefined)
    return (
      <CreateAccess
        profile={profile}
        access={creating}
        describe={access}
        close={() => {
          create(undefined);
        }}
      />
    );
  if (recipient !== undefined)
    return (
      <Grants
        profile={profile}
        recipient={recipient}
        describe={access}
        close={() => {
          edit(undefined);
        }}
      />
    );
  return (
    <>
      <Search label="Search accounts or agents" value={query} onChange={search} />
      <Menu
        label="Directory"
        choices={tabs}
        value={tab}
        onChange={(value) => {
          select(undefined);
          toggle(undefined);
          search("");
          setTab(value);
        }}
      />
      {manage && tab !== "Agents" && (selected === undefined || tab === "Pending") && (
        <Section>
          <Row
            title="Invite someone"
            icon="person.badge.plus"
            detail="Create a single-use link"
            onPress={() => {
              create({ kind: "invitation" });
            }}
          />
        </Section>
      )}
      {tab === "Agents" && (
        <Section>
          <Row
            title="Create an agent"
            icon="cpu"
            detail="Use limited access from your account"
            onPress={() => {
              create({ kind: "agent" });
            }}
          />
        </Section>
      )}
      <Read<Schemas["Directory"]>
        profile={profile}
        sensitive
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
        {(data) => {
          const owner = (id: string) =>
            data.users.find((item) => item.user.id === id)?.user.username ?? id;
          if (tab === "Agents") {
            const agents = data.credentials.filter(
              (item) => item.kind === "agent" && matches(item.name, owner(item.user_id)),
            );
            return agents.length === 0 ? (
              <Row title="No matching agents" />
            ) : (
              agents.map((item) => credential(item, owner(item.user_id)))
            );
          }
          if (tab === "Pending") {
            const invites = data.invitations.filter((item) =>
              matches(owner(item.issuer_id), item.id),
            );
            return invites.length === 0 ? (
              <Row title="No pending links" />
            ) : (
              invites.map((item) => (
                <Section key={item.id}>
                  <Row
                    title={
                      typeof item.user_id === "string"
                        ? `Enrollment for ${owner(item.user_id)}`
                        : `Invitation by ${owner(item.issuer_id)}`
                    }
                    detail={`${access(item.grants)}\nExpires ${new Date(item.expires_at * 1000).toLocaleString()}`}
                  />
                  <Button
                    disabled={pending}
                    destructive
                    title="Revoke link"
                    onPress={() => {
                      change(
                        { action: "revoke_invitation", id: item.id },
                        "Revoke link",
                        item.id,
                        "The link will stop working.",
                      );
                    }}
                  />
                </Section>
              ))
            );
          }
          const people = data.users.filter(({ user }) => matches(user.username, user.display_name));
          if (people.length === 0) return <Row title="No matching accounts" />;
          const account = people.find(({ user }) => user.id === selected);
          if (account === undefined)
            return (
              <Section>
                {people.map(({ user, grants }) => (
                  <Row
                    key={user.id}
                    title={user.display_name}
                    value={user.username}
                    detail={access(grants)}
                    icon="person.crop.circle"
                    onPress={() => {
                      select(user.id);
                    }}
                  />
                ))}
              </Section>
            );
          const { user, grants } = account;
          const path = "/dashboard/accounts/" + encodeURIComponent(user.id);
          const own =
            profile.origin === undefined ? user.id === "1" : profile.account.id === user.id;
          const keys = data.passkeys.filter((item) => item.user_id === user.id);
          return (
            <>
              <Section>
                <Button
                  title="All accounts"
                  onPress={() => {
                    select(undefined);
                  }}
                />
                <Row title={user.display_name} value={user.username} detail={access(grants)} />
                {manage ? (
                  <Button
                    title="Edit grants"
                    disabled={pending}
                    onPress={() => {
                      edit({ kind: "account", id: user.id, label: user.username, grants });
                    }}
                  />
                ) : null}
                <Button
                  title="Edit username"
                  disabled={pending}
                  onPress={() => {
                    rename("Username", user.username, (username) => ({
                      action: "update_user",
                      user_id: user.id,
                      username,
                      display_name: user.display_name,
                    }));
                  }}
                />
                <Button
                  title="Edit display name"
                  disabled={pending}
                  onPress={() => {
                    rename(user.username, user.display_name, (display_name) => ({
                      action: "update_user",
                      user_id: user.id,
                      username: user.username,
                      display_name,
                    }));
                  }}
                />
              </Section>
              {keys.length === 0 && !own && !manage ? null : (
                <Section title="Passkeys">
                  {own &&
                    (profile.origin === undefined ? (
                      <Row
                        title="Add passkey"
                        icon="safari"
                        detail="Sign in to a dashboard to save a passkey."
                      />
                    ) : (
                      <DashboardLink
                        profile={profile}
                        title="Add passkey"
                        detail={"Use the dashboard as " + user.username + " on " + profile.origin}
                        path={path + "?tab=access"}
                      />
                    ))}
                  {(own || manage) && (
                    <Button
                      title="Create enrollment link"
                      disabled={pending}
                      onPress={() => {
                        create({ kind: "enrollment", user });
                      }}
                    />
                  )}
                  {own && profile.origin !== undefined && (
                    <Button
                      title="Sign in again"
                      onPress={() => {
                        router.push({ pathname: "/add-profile", params: { reauth: profile.id } });
                      }}
                    />
                  )}
                  {keys.flatMap((key) => [
                    <Row
                      key={key.id}
                      title={key.name}
                      icon="key"
                      hint="Rename this passkey"
                      onPress={() => {
                        rename("Rename passkey", key.name, (name) => ({
                          action: "rename_passkey",
                          name,
                          id: key.id,
                        }));
                      }}
                    />,
                    <Button
                      key={`remove-${key.id}`}
                      title={`Remove ${key.name}`}
                      disabled={pending}
                      destructive
                      onPress={() => {
                        change(
                          { action: "remove_passkey", id: key.id, cascade: false },
                          "Remove passkey",
                          `${user.username} • ${key.name}`,
                          "This passkey will no longer sign in. Removal is permanent.",
                        );
                      }}
                    />,
                  ])}
                </Section>
              )}
              {own && (
                <Section>
                  <Row
                    title="Create API token"
                    icon="key"
                    detail="For scripts and automation"
                    onPress={() => {
                      create({ kind: "token" });
                    }}
                  />
                </Section>
              )}
              {data.credentials
                .filter((item) => item.user_id === user.id)
                .map((item) => credential(item, user.username))}
              <Section>
                <Button
                  title="Revoke all sessions and tokens"
                  disabled={pending}
                  destructive
                  onPress={() => {
                    change(
                      { action: "revoke_all", user_id: user.id, cascade: false },
                      "Revoke all",
                      user.username,
                      "This signs the account out on every device and revokes its tokens.",
                    );
                  }}
                />
                <Button
                  title="Delete account"
                  destructive
                  disabled={pending}
                  onPress={() => {
                    change(
                      { action: "delete_user", user_id: user.id, cascade: false },
                      "Delete account",
                      `${user.username} • ${user.display_name}`,
                      "Permanently remove this account, its passkeys, sessions, tokens and links. Its audit history remains.",
                    );
                  }}
                />
              </Section>
            </>
          );
        }}
      </Read>
    </>
  );
}
