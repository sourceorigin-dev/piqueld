/**
 * A profile's applications, with each environment's state. A picker narrows
 * the list to those that need attention.
 */

import { Host, Picker } from "@expo/ui";
import { useState } from "react";
import { StyleSheet, View } from "react-native";

import { useRouteProfile } from "../../../profiles.ts";
import { environmentStatus, needsAttention } from "../../../status.ts";
import { MissingProfile, Row, Screen, Section } from "../../../ui.tsx";

/** Which applications the list shows. */
type Filter = "all" | "attention";

/** What the list says when a filter shows nothing. */
const empty: Record<Filter, string> = {
  all: "No applications yet.",
  attention: "No application needs attention.",
};

export default function Applications() {
  const profile = useRouteProfile();
  const [filter, setFilter] = useState<Filter>("all");
  if (profile === undefined) return <MissingProfile />;
  const applications = profile.applications.map((application) => {
    const environments = application.environments.map(({ name, status }) => ({
      name,
      state: status?.state ?? "not_deployed",
    }));
    return {
      application,
      environments,
      attention: environments.some(({ state }) => needsAttention(state)),
    };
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
      <Section {...(shown.length === 0 ? { footer: empty[filter] } : {})}>
        {shown.map(({ application, environments, attention }) => (
          <Row
            key={application.id}
            title={application.name}
            detail={
              environments.length === 0
                ? "No environments"
                : environments
                    .map(({ name, state }) => `${name}: ${environmentStatus[state].label}`)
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
