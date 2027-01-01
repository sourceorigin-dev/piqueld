import type { Schemas } from "@piqueld/client";
import { router, Stack } from "expo-router";
import { useState } from "react";

import { permitted } from "@/commands.ts";
import { Directory, identify, isOwn, useAccounts } from "@/directory.tsx";
import { describe, summary } from "@/grants.tsx";
import { HeaderItems } from "@/header.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { dateTime, since } from "@/time.ts";
import { Empty, Row, Section } from "@/ui.tsx";

export default function Accounts() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const [query, search] = useState("");
  const manage = profile.origin === undefined || permitted(profile, undefined, "accounts:manage");
  const create = (kind: "invitation" | "agent" | "token") => () => {
    router.push({
      pathname: "/profiles/[profile]/accounts/create",
      params: { profile: profile.id, kind },
    });
  };
  return (
    <>
      <Stack.SearchBar
        placeholder="Find a person or agent"
        placement="integratedButton"
        autoCapitalize="none"
        onChangeText={({ nativeEvent }) => {
          search(nativeEvent.text);
        }}
      />
      <HeaderItems
        items={[
          {
            title: "Give access",
            icon: "plus",
            items: [
              manage
                ? {
                    title: "Invite someone",
                    icon: "person.badge.plus",
                    detail: "A link that works once",
                    run: create("invitation"),
                  }
                : null,
              {
                title: "New agent",
                icon: "cpu",
                detail: "Limited access through your account",
                run: create("agent"),
              },
              {
                title: "New API token",
                icon: "key",
                detail: "For scripts and automation",
                run: create("token"),
              },
            ],
          },
        ]}
      />
      <Directory profile={profile}>
        {(directory) => (
          <Lists profile={profile} directory={directory} term={query.trim().toLowerCase()} />
        )}
      </Directory>
    </>
  );
}

function Lists({
  profile,
  directory: { users, credentials, invitations },
  term,
}: {
  profile: ViewProfile;
  directory: Schemas["Directory"];
  term: string;
}) {
  const { change } = useAccounts(profile);
  const matches = (...parts: string[]) => parts.join(" ").toLowerCase().includes(term);
  const owner = (id: string) => users.find((item) => item.user.id === id)?.user.username ?? id;
  const people = users.filter(({ user }) => matches(user.username, user.display_name));
  const agents = credentials.filter(
    (item) => item.kind === "agent" && matches(item.name, owner(item.user_id)),
  );
  const links = invitations.filter((item) => matches(owner(item.user_id ?? item.issuer_id)));
  if (people.length + agents.length + links.length === 0)
    return <Empty icon="person.2" title="Nobody matches" />;
  return (
    <>
      {people.length === 0 ? null : (
        <Section title="People">
          {people.map(({ user, grants }) => (
            <Row
              key={user.id}
              title={user.display_name}
              {...(isOwn(profile, user.id) ? { value: "You" } : {})}
              detail={`${user.username}, ${summary(grants)}`}
              icon="person.crop.circle"
              onPress={() => {
                router.push({
                  pathname: "/profiles/[profile]/accounts/[person]",
                  params: { profile: profile.id, person: user.id },
                });
              }}
            />
          ))}
        </Section>
      )}
      {agents.length === 0 ? null : (
        <Section title="Agents">
          {agents.map((item) => (
            <Row
              key={item.id}
              title={identify(item).title}
              icon="cpu"
              {...(item.paused === true ? { value: "Paused", tone: "warn" as const } : {})}
              detail={`For ${owner(item.user_id)}, used ${since(item.last_used_at * 1000)}`}
              onPress={() => {
                router.push({
                  pathname: "/profiles/[profile]/accounts/credential",
                  params: { profile: profile.id, credential: item.id },
                });
              }}
            />
          ))}
        </Section>
      )}
      {links.length === 0 ? null : (
        <Section title="Waiting to be used" footer="Tap a link to revoke it.">
          {links.map((item) => {
            const title =
              typeof item.user_id === "string"
                ? `New passkey for ${owner(item.user_id)}`
                : `Invitation from ${owner(item.issuer_id)}`;
            return (
              <Row
                key={item.id}
                title={title}
                icon="link"
                hint="Revokes this link"
                detail={[
                  `Until ${dateTime(item.expires_at * 1000)}`,
                  typeof item.user_id === "string" ? null : describe(profile, item.grants),
                ]
                  .filter(Boolean)
                  .join("\n")}
                onPress={() => {
                  change({
                    command: { action: "revoke_invitation", id: item.id },
                    title: "Revoke this link?",
                    message: `${title} stops working.`,
                    verb: "Revoke",
                    done: "Link revoked",
                  });
                }}
              />
            );
          })}
        </Section>
      )}
    </>
  );
}
