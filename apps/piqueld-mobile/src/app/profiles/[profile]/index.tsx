/**
 * A profile's overview: whether anything needs attention, what is changing,
 * and the installation's size.
 */

import { Stack, router } from "expo-router";

import { useRouteProfile } from "../../../profiles.ts";
import { operationLabel, problemStatus } from "../../../status.ts";
import { Headline, MissingProfile, Row, Screen, Section, clock } from "../../../ui.tsx";

export default function Overview() {
  const profile = useRouteProfile();
  if (profile === undefined) return <MissingProfile />;
  const { overview, session } = profile;
  const header = <Stack.Screen options={{ title: profile.name }} />;
  const account =
    session === undefined ? null : <Row title="Signed in as" value={session.account.username} />;
  if (overview === undefined) {
    return (
      <Screen>
        {header}
        <Headline
          title="No application access"
          detail="Ask an administrator for apps:read access to view the overview."
          tone="muted"
        />
        <Section>{account}</Section>
      </Screen>
    );
  }
  const healthy = overview.healthy_replicas ?? undefined;
  const desired = overview.desired_replicas ?? undefined;
  return (
    <Screen>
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
        {account}
        {healthy === undefined || desired === undefined ? null : (
          <Row
            title="Healthy replicas"
            value={`${String(healthy)} of ${String(desired)}`}
            tone={healthy < desired ? "warn" : "ok"}
          />
        )}
      </Section>
    </Screen>
  );
}
