import { router, Stack } from "expo-router";
import { useState } from "react";
import { Keyboard } from "react-native";

import { deploymentLink } from "@/browse.tsx";
import { permitted } from "@/commands.ts";
import { running } from "@/deploymentStatus.ts";
import { HeaderItems } from "@/header.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { needsAttention } from "@/status.ts";
import { Button, Empty, Row, Section } from "@/ui.tsx";

const filters = ["All", "Needs attention", "In progress"] as const;

export default function Applications() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const [filter, setFilter] = useState<(typeof filters)[number]>("All");
  const [search, setSearch] = useState("");
  const terms = search.trim().toLowerCase().split(/\s+/);
  const matches = (text: string) => terms.every((term) => text.toLowerCase().includes(term));
  const shown = profile.applications
    .flatMap((application) => {
      const environments = application.environments.filter((env) => {
        const status = running(env);
        return (
          (filter === "All" ||
            (filter === "Needs attention" ? needsAttention(status) : status.tone === "pending")) &&
          matches(`${application.name} ${env.name} ${status.label}`)
        );
      });
      return environments.length > 0 || (filter === "All" && matches(application.name))
        ? [{ application, environments }]
        : [];
    })
    .sort((a, b) => a.application.name.localeCompare(b.application.name));
  const create =
    profile.origin === undefined || permitted(profile, undefined, "apps:create")
      ? () => {
          router.push({
            pathname: "/profiles/[profile]/editor",
            params: { profile: profile.id },
          });
        }
      : undefined;
  return (
    <>
      <Stack.SearchBar
        placeholder="Apps, environments or status"
        autoCapitalize="none"
        hideWhenScrolling={false}
        onChangeText={({ nativeEvent }) => {
          setSearch(nativeEvent.text);
        }}
      />
      <HeaderItems
        items={[
          {
            title: "Filter by status",
            icon:
              filter === "All"
                ? "line.3.horizontal.decrease"
                : "line.3.horizontal.decrease.circle.fill",
            items: filters.map((title) => ({
              title,
              on: filter === title,
              run: () => {
                setFilter(title);
              },
            })),
          },
          create === undefined ? null : { title: "New application", icon: "plus", run: create },
        ]}
      />
      {shown.length > 0 ? null : profile.applications.length === 0 ? (
        <Empty
          icon="shippingbox"
          title="No applications yet"
          detail={
            create === undefined
              ? "Applications you can read appear here."
              : "Describe one in TOML, or point piqueld at a manifest in Git."
          }
        >
          {create === undefined ? null : <Button title="New application" onPress={create} />}
        </Empty>
      ) : (
        <Empty
          icon="magnifyingglass"
          title={filter === "All" ? "No matches" : `Nothing ${filter.toLowerCase()}`}
        >
          {filter === "All" ? null : (
            <Button
              title="Show all applications"
              onPress={() => {
                setFilter("All");
              }}
            />
          )}
        </Empty>
      )}
      {shown.map(({ application, environments }) => (
        <Section key={application.id}>
          <Row
            strong
            title={application.name}
            {...(application.delete_intent
              ? { value: "Deleting", tone: "pending" }
              : application.environments.length === 0
                ? { value: "No environments" }
                : {})}
            hint="Shows this application’s environments, releases and settings"
            onPress={() => {
              Keyboard.dismiss();
              router.push({
                pathname: "/profiles/[profile]/applications/[application]",
                params: { profile: profile.id, application: application.id },
              });
            }}
          />
          {environments.map((env) => {
            const status = running(env);
            return (
              <Row
                key={env.id}
                title={env.name}
                value={status.label}
                tone={status.tone}
                {...deploymentLink(profile.id, application.id, env.id)}
              />
            );
          })}
        </Section>
      ))}
    </>
  );
}
