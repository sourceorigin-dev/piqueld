/**
 * A profile's applications, with each environment's state. A picker narrows
 * the list to those that need attention.
 */

import { Host, Picker } from "@expo/ui";
import { router, useLocalSearchParams } from "expo-router";
import { StyleSheet, View } from "react-native";

import { Dashboard, Unavailable } from "../../../browse.tsx";
import { running } from "../../../deploymentStatus.ts";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { needsAttention } from "../../../status.ts";
import { Row, Section } from "../../../ui.tsx";

/** Which applications the list shows. */
type Filter = "all" | "attention";

/** What the list says when a filter shows nothing. */
const empty: Record<Filter, string> = {
  all: "No applications yet.",
  attention: "No application needs attention.",
};

export default function Applications() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const params = useLocalSearchParams<{ filter?: string }>();
  const filter = params.filter === "attention" ? "attention" : "all";
  if (profile.overview === undefined) return <Unavailable />;
  const applications = profile.applications.map((application) => {
    const environments = application.environments.map((environment) => ({
      name: environment.name,
      status: running(environment),
    }));
    return {
      application,
      environments,
      attention: environments.some(({ status }) => needsAttention(status)),
    };
  });
  const shown = filter === "all" ? applications : applications.filter(({ attention }) => attention);
  return (
    <>
      <View style={styles.filter}>
        <Host matchContents>
          <Picker<Filter>
            selectedValue={filter}
            onValueChange={(filter) => {
              router.setParams({ filter });
            }}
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
                : environments.map(({ name, status }) => `${name}: ${status.label}`).join(", ")
            }
            hint="Shows this application’s environments"
            onPress={() => {
              router.push({
                pathname: "/profiles/[profile]/applications/[application]",
                params: { profile: profile.id, application: application.id },
              });
            }}
            {...(attention ? { value: "Needs attention", tone: "bad" as const } : {})}
          />
        ))}
      </Section>
      <Dashboard profile={profile} />
    </>
  );
}

const styles = StyleSheet.create({
  filter: {
    alignItems: "flex-start",
    marginBottom: -12,
  },
});
