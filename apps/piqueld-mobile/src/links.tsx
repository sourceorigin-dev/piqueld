import { Choice, Items, type PartProps } from "./config.tsx";
import { Input, Section, Toggle } from "./ui.tsx";

/** The services other applications can reach over a private connection. */
export function Exports(props: PartProps) {
  const services = (props.spec.services ?? []).map(({ name }) => name);
  return (
    <Items
      {...props}
      title="Shared with applications"
      noun="export"
      footer="A private connection to one of these services, without a route."
      items={(props.spec.exports ?? []).map(({ applications, ...rest }) => ({
        ...rest,
        applications: applications.join(", "),
      }))}
      row={({ service, applications, previews }) => ({
        title: service,
        detail: `To ${applications}${previews ? ", and their previews" : ""}`,
      })}
      empty={{ service: services[0] ?? "", previews: false, applications: "" }}
      valid={({ service, applications }, others) =>
        service !== "" &&
        applications.trim() !== "" &&
        others.every((other) => other.service !== service)
      }
      edit={(value) => ({
        part: "exports",
        body: {
          value: value.map(({ applications, ...rest }) => ({
            ...rest,
            applications: applications.split(/[\s,]+/).filter((name) => name !== ""),
          })),
        },
      })}
      removal="Applications that import the service lose it at their next deployment."
    >
      {({ service, applications, previews }, change) => (
        <Section footer="Each environment shares it with the environment of the same name.">
          <Choice
            label="Service"
            options={Object.fromEntries(services.map((name) => [name, name]))}
            value={service}
            onChange={(value) => {
              change({ service: value });
            }}
          />
          <Input
            label="Applications, separated by commas"
            placeholder="notes, billing"
            value={applications}
            onChangeText={(text) => {
              change({ applications: text });
            }}
          />
          <Toggle
            title="Their previews too"
            value={previews}
            onChange={(value) => {
              change({ previews: value });
            }}
          />
        </Section>
      )}
    </Items>
  );
}

/** The services of other applications this one reaches over a private connection. */
export function Imports(props: PartProps) {
  return (
    <Items
      {...props}
      title="From other applications"
      noun="import"
      footer="Services reach one at service.application once it’s shared with this application."
      items={props.spec.imports ?? []}
      row={({ application, service, environment }) => ({
        title: `${service}.${application}`,
        detail:
          typeof environment === "string"
            ? `In ${environment}`
            : "In the environment of the same name",
      })}
      empty={{ application: "", service: "", environment: null }}
      valid={({ application, service }) => application !== "" && service !== ""}
      edit={(value) => ({ part: "imports", body: { value } })}
      removal="This application’s services lose it at the next deployment."
    >
      {({ application, service, environment }, change) => (
        <Section footer="Without an environment, each one reaches its namesake.">
          <Input
            label="Application"
            placeholder="auth"
            value={application}
            onChangeText={(text) => {
              change({ application: text.trim() });
            }}
          />
          <Input
            label="Service"
            placeholder="api"
            value={service}
            onChangeText={(text) => {
              change({ service: text.trim() });
            }}
          />
          <Input
            label="Environment (optional)"
            placeholder="The same name"
            value={environment ?? ""}
            onChangeText={(text) => {
              change({ environment: text.trim() === "" ? null : text.trim() });
            }}
          />
        </Section>
      )}
    </Items>
  );
}
