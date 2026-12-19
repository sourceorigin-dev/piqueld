/**
 * A profile's applications, from the daemon's `GET /api/v1/applications`,
 * with each environment's state. A native picker narrows the list to those
 * that need attention.
 */

import { Host, Picker } from "@expo/ui";
import { useState } from "react";
import { StyleSheet, View } from "react-native";

import { useRouteProfile } from "../../../profiles.ts";
import { environmentStatus, needsAttention, noStatus } from "../../../status.ts";
import { MissingProfile, Row, Screen, Section } from "../../../ui.tsx";

/** Which applications the list shows. */
type Filter = "all" | "attention";

export default function Applications() {
  const profile = useRouteProfile();
  const [filter, setFilter] = useState<Filter>("all");
  if (profile === undefined) return <MissingProfile />;
  const applications = profile.applications.map((application) => {
    const states = application.environments.map(
      (environment) => environment.status?.state ?? "not_deployed",
    );
    return { application, states, attention: states.some(needsAttention) };
  });
  const shown = filter === "all" ? applications : applications.filter(({ attention }) => attention);
  return (
    <Screen>
      <View style={styles.filter}>
        <Host matchContents>
          <Picker<Filter>
            selectedValue={filter}
            onValueChange={setFilter}
            accessibilityLabel="Show applications"
          >
            <Picker.Item label="All applications" value="all" />
            <Picker.Item label="Needs attention" value="attention" />
          </Picker>
        </Host>
      </View>
      <Section {...(shown.length === 0 ? { footer: "Every application is running." } : {})}>
        {shown.map(({ application, states, attention }) => (
          <Row
            key={application.id}
            title={application.name}
            detail={
              application.environments.length === 0
                ? "No environments"
                : application.environments
                    .map(({ name }, index) => {
                      const state = states[index];
                      return `${name}: ${(state === undefined ? noStatus : environmentStatus[state]).label}`;
                    })
                    .join(", ")
            }
            {...(attention ? { value: "Needs attention", tone: "bad" as const } : {})}
          />
        ))}
      </Section>
    </Screen>
  );
}

const styles = StyleSheet.create({
  filter: {
    alignItems: "flex-start",
    marginBottom: -12,
  },
});
