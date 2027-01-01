import type { Schemas } from "@piqueld/client";
import { router, Stack, useLocalSearchParams } from "expo-router";
import { Alert } from "react-native";

import { Unavailable } from "@/browse.tsx";
import { permitted } from "@/commands.ts";
import { Directory, identify, isOwn, useAccounts } from "@/directory.tsx";
import { scopes } from "@/grants.tsx";
import { HeaderItems } from "@/header.tsx";
import { AddPasskey } from "@/passkeys.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { since } from "@/time.ts";
import { toast } from "@/toast.tsx";
import { Row, Section } from "@/ui.tsx";

export default function Person() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { person } = useLocalSearchParams<{ person: string }>();
  return (
    <Directory profile={profile}>
      {(directory) => {
        const account = directory.users.find(({ user }) => user.id === person);
        return account === undefined ? (
          <Unavailable />
        ) : (
          <Account profile={profile} directory={directory} {...account} />
        );
      }}
    </Directory>
  );
}

/** One account: what it may do, how it signs in, and where it is signed in. */
function Account({
  profile,
  directory,
  user,
  grants,
}: Schemas["Directory"]["users"][number] & {
  profile: ViewProfile;
  directory: Schemas["Directory"];
}) {
  const { pending, change, rename } = useAccounts(profile);
  const params = { profile: profile.id };
  const own = isOwn(profile, user.id);
  const manage = profile.origin === undefined || permitted(profile, undefined, "accounts:manage");
  const keys = directory.passkeys.filter((item) => item.user_id === user.id);
  const sessions = directory.credentials.filter((item) => item.user_id === user.id);
  const who = own ? "your account" : user.username;
  return (
    <>
      <Stack.Screen options={{ title: user.display_name }} />
      <HeaderItems
        items={[
          own || manage
            ? {
                title: "Manage account",
                icon: "ellipsis",
                items: [
                  {
                    title: "Change name",
                    icon: "pencil",
                    detail: user.display_name,
                    disabled: pending,
                    run: () => {
                      rename("Name", user.display_name, (display_name) => ({
                        action: "update_user",
                        user_id: user.id,
                        username: user.username,
                        display_name,
                      }));
                    },
                  },
                  {
                    title: "Change username",
                    icon: "at",
                    detail: user.username,
                    disabled: pending,
                    run: () => {
                      rename("Username", user.username, (username) => ({
                        action: "update_user",
                        user_id: user.id,
                        username,
                        display_name: user.display_name,
                      }));
                    },
                  },
                  {
                    group: [
                      {
                        title: "Sign out everywhere",
                        icon: "rectangle.portrait.and.arrow.right",
                        destructive: true,
                        disabled: pending,
                        run: () => {
                          change({
                            command: { action: "revoke_all", user_id: user.id, cascade: false },
                            title: `Sign ${who} out everywhere?`,
                            message: "Ends every session and revokes every token and agent.",
                            verb: "Sign out",
                            done: `Signed ${user.username} out everywhere`,
                          });
                        },
                      },
                      {
                        title: "Delete account",
                        icon: "trash",
                        destructive: true,
                        disabled: pending,
                        run: () => {
                          change({
                            command: { action: "delete_user", user_id: user.id, cascade: false },
                            title: `Delete ${who}?`,
                            message:
                              "Permanently removes the account with its passkeys, sessions, tokens and links. Its audit history stays.",
                            verb: "Delete",
                            done: () => {
                              router.back();
                              toast(`Deleted ${user.username}`);
                            },
                          });
                        },
                      },
                    ],
                  },
                ],
              }
            : null,
        ]}
      />
      <Section title="Access">
        <Row title={user.username} icon="person.crop.circle" {...(own ? { value: "You" } : {})} />
        {scopes(profile, grants).map(({ name, permissions }) => (
          <Row key={name} title={name} detail={permissions.join(", ")} />
        ))}
        {manage ? (
          <Row
            title="Change access"
            icon="slider.horizontal.3"
            onPress={() => {
              router.push({
                pathname: "/profiles/[profile]/accounts/grants",
                params: { ...params, person: user.id },
              });
            }}
          />
        ) : null}
      </Section>
      {keys.length === 0 && !own && !manage ? null : (
        <Section title="Passkeys">
          {keys.map((key) => (
            <Row
              key={key.id}
              title={key.name}
              icon="person.badge.key"
              hint="Renames or removes this passkey"
              onPress={() => {
                Alert.alert(key.name, undefined, [
                  {
                    text: "Rename",
                    onPress: () => {
                      rename("Passkey name", key.name, (name) => ({
                        action: "rename_passkey",
                        name,
                        id: key.id,
                      }));
                    },
                  },
                  {
                    text: "Remove",
                    style: "destructive",
                    onPress: () => {
                      change({
                        command: { action: "remove_passkey", id: key.id, cascade: false },
                        title: `Remove ${key.name}?`,
                        message: `${user.username} can no longer sign in with this passkey.`,
                        verb: "Remove",
                        done: `Removed ${key.name}`,
                      });
                    },
                  },
                  { text: "Cancel", style: "cancel" },
                ]);
              }}
            />
          ))}
          {own && <AddPasskey profile={profile} />}
          {(own || manage) && (
            <Row
              title="Create a link for a new passkey"
              icon="link"
              onPress={() => {
                router.push({
                  pathname: "/profiles/[profile]/accounts/create",
                  params: { ...params, kind: "enrollment", person: user.id },
                });
              }}
            />
          )}
        </Section>
      )}
      {sessions.length === 0 ? null : (
        <Section title="Sessions, tokens and agents">
          {sessions.map((item) => {
            const { title, icon, kind } = identify(item);
            return (
              <Row
                key={item.id}
                title={title}
                icon={icon}
                {...(item.paused === true ? { value: "Paused", tone: "warn" as const } : {})}
                detail={`${title === kind ? "" : `${kind}, `}used ${since(item.last_used_at * 1000)}`}
                onPress={() => {
                  router.push({
                    pathname: "/profiles/[profile]/accounts/credential",
                    params: { ...params, credential: item.id },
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
