import { router } from "expo-router";
import { useState } from "react";
import { Keyboard, View } from "react-native";

import { Dashboard, deploymentLink } from "../../../browse.tsx";
import { permitted } from "../../../commands.ts";
import { running } from "../../../deploymentStatus.ts";
import { Filters, Search } from "../../../filters.tsx";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { needsAttention } from "../../../status.ts";
import { Button, Row, Section } from "../../../ui.tsx";

const choices = ["All", "Needs attention", "In progress"] as const;

export default function Applications() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const [filter, setFilter] = useState<(typeof choices)[number]>("All");
  const [search, setSearch] = useState("");
  const terms = search.trim().toLowerCase().split(/\s+/);
  const matches = (text: string) => terms.every((term) => text.toLowerCase().includes(term));
  const shown = profile.applications.flatMap((application) => {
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
  });
  return (
    <>
      <View style={{ gap: 8 }}>
        <Search label="Search apps, environments or status" value={search} onChange={setSearch} />
        <Filters
          choices={choices}
          value={filter}
          onChange={(choice) => {
            Keyboard.dismiss();
            setFilter(choice);
          }}
        />
      </View>
      {search === "" &&
      filter === "All" &&
      (profile.origin === undefined || permitted(profile, undefined, "apps:create")) ? (
        <Section>
          <Row
            title="New application"
            icon="plus.circle"
            onPress={() => {
              router.push({
                pathname: "/profiles/[profile]/editor",
                params: { profile: profile.id },
              });
            }}
          />
        </Section>
      ) : null}
      {shown.length === 0 ? (
        <Section>
          <Row title={profile.applications.length === 0 ? "No applications yet" : "No matches"} />
          {profile.applications.length === 0 ? null : (
            <Button
              title="Clear filters"
              onPress={() => {
                setFilter("All");
                setSearch("");
              }}
            />
          )}
        </Section>
      ) : null}
      {shown.map(({ application, environments }) => (
        <Section key={application.id}>
          <Row
            icon="shippingbox"
            title={application.name}
            value={`Rev ${String(application.generation)}`}
            {...(application.environments.length === 0 ? { detail: "No environments" } : {})}
            hint="Shows all environments for this application"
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
              <View key={env.id} style={{ paddingLeft: 38 }}>
                <Row
                  title={env.name}
                  value={status.label}
                  tone={status.tone}
                  {...deploymentLink(profile.id, application.id, env.id)}
                />
              </View>
            );
          })}
        </Section>
      ))}
      <Dashboard profile={profile} />
    </>
  );
}
