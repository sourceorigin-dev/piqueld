import type { Schemas } from "@piqueld/client";
import { router, Stack, useLocalSearchParams } from "expo-router";

import { Unavailable } from "@/browse.tsx";
import { Directory, identify, useAccounts } from "@/directory.tsx";
import { scopes } from "@/grants.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { dateTime, since } from "@/time.ts";
import { toast } from "@/toast.tsx";
import { Button, Headline, Row, Section } from "@/ui.tsx";

export default function Credential() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { credential } = useLocalSearchParams<{ credential: string }>();
  return (
    <Directory profile={profile}>
      {({ credentials, users }) => {
        const item = credentials.find(({ id }) => id === credential);
        if (item === undefined) return <Unavailable />;
        const owner = users.find(({ user }) => user.id === item.user_id)?.user;
        return <Detail profile={profile} item={item} owner={owner?.username ?? item.user_id} />;
      }}
    </Directory>
  );
}

/** One session, token or agent: what it can do, what it did, and how to end it. */
function Detail({
  profile,
  item,
  owner,
}: {
  profile: ViewProfile;
  item: Schemas["CredentialView"];
  owner: string;
}) {
  const { pending, change } = useAccounts(profile);
  const { title, kind } = identify(item);
  const agent = item.kind === "agent";
  const paused = item.paused === true;
  const limited = Array.isArray(item.grants) ? scopes(profile, item.grants) : undefined;
  return (
    <>
      <Stack.Screen options={{ title: kind }} />
      <Headline
        title={title}
        tone={paused ? "warn" : "ok"}
        detail={`${paused ? "Paused. " : ""}Acts for ${owner}, used ${since(item.last_used_at * 1000)}`}
      />
      <Section title="Access">
        {limited === undefined ? (
          <Row title={`Everything ${owner} can do`} />
        ) : limited.length === 0 ? (
          <Row title="No access" />
        ) : (
          limited.map(({ name, permissions }) => (
            <Row key={name} title={name} detail={permissions.join(", ")} />
          ))
        )}
        {agent && limited !== undefined && (
          <Row
            title="Change access"
            icon="slider.horizontal.3"
            onPress={() => {
              router.push({
                pathname: "/profiles/[profile]/accounts/grants",
                params: { profile: profile.id, credential: item.id },
              });
            }}
          />
        )}
      </Section>
      <Section>
        {typeof item.expires_at === "number" ? (
          <Row title="Expires" value={dateTime(item.expires_at * 1000)} />
        ) : null}
        <Row title="ID" code detail={item.id} />
        <Row
          title="Requests it made"
          icon="list.bullet.rectangle"
          onPress={() => {
            router.push({
              pathname: "/profiles/[profile]/audit",
              params: { profile: profile.id, credential: item.id },
            });
          }}
        />
      </Section>
      <Section>
        {agent && (
          <Button
            disabled={pending}
            title={paused ? "Resume agent" : "Pause agent"}
            onPress={() => {
              change({
                command: { action: paused ? "resume_agent" : "pause_agent", id: item.id },
                title: `${paused ? "Resume" : "Pause"} ${title}?`,
                message: paused
                  ? "It can use its access again."
                  : "Its requests are refused until you resume it.",
                verb: paused ? "Resume" : "Pause",
                destructive: false,
                done: `${paused ? "Resumed" : "Paused"} ${title}`,
              });
            }}
          />
        )}
        <Button
          disabled={pending}
          destructive
          title={item.kind === "browser" || item.kind === "cli" ? "End session" : "Revoke"}
          onPress={() => {
            change({
              command: { action: "revoke_credential", id: item.id, cascade: false },
              title: `Revoke ${title}?`,
              message: "It stops working immediately.",
              verb: "Revoke",
              done: () => {
                router.back();
                toast(`Revoked ${title}`);
              },
            });
          }}
        />
      </Section>
    </>
  );
}
