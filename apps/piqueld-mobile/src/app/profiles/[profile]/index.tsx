/**
 * A profile's overview: whether anything needs attention, what is changing,
 * and the installation's size.
 */

import { Stack, router } from "expo-router";

import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { operationLabel, problemStatus } from "../../../status.ts";
import { Headline, Row, Section, clock } from "../../../ui.tsx";

export default function Overview() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { overview } = profile;
  const header = <Stack.Screen options={{ title: profile.name }} />;
  if (overview === undefined) {
    return (
      <>
        {header}
        <Headline
          title="No application access"
          detail="Ask an administrator for apps:read access to view the overview."
          tone="muted"
        />
      </>
    );
  }
  const healthy = overview.healthy_replicas ?? undefined;
  const desired = overview.desired_replicas ?? undefined;
  return (
    <>
      {header}
      <Headline
        title={
          overview.problem_count === 0
            ? "No problems reported"
            : `${String(overview.problem_count)} ${overview.problem_count === 1 ? "problem needs" : "problems need"} attention`
        }
        detail={`Updated at ${clock(overview.as_of_ms)}`}
        tone={overview.problem_count === 0 ? "ok" : "bad"}
      />
      {overview.problems.length === 0 ? null : (
        <Section title="Needs attention">
          {overview.problems.map((problem) => (
            <Row
              key={`${problem.environment_id}-${problem.kind}`}
              title={`${problem.application}, ${problem.environment}`}
              detail={problem.reason}
              value={problemStatus[problem.kind].label}
              tone={problemStatus[problem.kind].tone}
            />
          ))}
        </Section>
      )}
      {overview.active.length === 0 ? null : (
        <Section title="In progress">
          {overview.active.map((change) => (
            <Row
              key={change.operation_id}
              title={`${change.application}, ${change.environment}`}
              detail={`Generation ${String(change.target_generation)}`}
              value={operationLabel[change.kind]}
              tone="pending"
            />
          ))}
        </Section>
      )}
      <Section title="Installation">
        <Row
          title="Applications"
          value={String(overview.applications)}
          hint="Lists the applications"
          onPress={() => {
            router.push({
              pathname: "/profiles/[profile]/applications",
              params: { profile: profile.id },
            });
          }}
        />
        <Row title="Environments" value={String(overview.environments)} />
        <Row title="Previews" value={String(overview.previews)} />
        {healthy === undefined || desired === undefined ? null : (
          <Row
            title="Healthy replicas"
            value={`${String(healthy)} of ${String(desired)}`}
            tone={healthy < desired ? "warn" : "ok"}
          />
        )}
      </Section>
    </>
  );
}
