import type { Schemas } from "@piqueld/client";

import { argumentRows } from "./arguments.tsx";
import { Choice, Form, NumberInput, type ServicePartProps } from "./config.tsx";
import { Input, Section, Toggle } from "./ui.tsx";

type Check = Schemas["HealthCheck"];

const timing = {
  interval_seconds: 10,
  timeout_seconds: 3,
  retries: 3,
  start_period_seconds: 0,
};
const kinds = { None: undefined, "HTTP request": "http", Command: "command" } as const;

/** What a service’s health check does, in a few words. */
export function describeCheck(check: Schemas["Service"]["healthcheck"]) {
  switch (check?.type) {
    case "http":
      return `HTTP on port ${String(check.port)} at ${check.path}`;
    case "command":
      return check.command.join(" ");
    case undefined:
      return "None";
  }
}

/** How piqueld tells that one service is ready and healthy. */
export function Health({ service, ...context }: ServicePartProps) {
  const saved = { check: service.healthcheck ?? null };
  return (
    <Form<{ check: Check | null }>
      {...context}
      noun="health check"
      saved={saved}
      empty={saved}
      valid={({ check }) =>
        check === null ||
        (check.type === "http"
          ? check.port !== 0 && check.path !== ""
          : (check.command[0] ?? "").trim() !== "")
      }
      edit={({ check }) => ({ service: service.name, part: "healthcheck", body: { value: check } })}
    >
      {({ check }, change) => {
        const count = (name: keyof typeof timing, label: string) =>
          check === null ? null : (
            <NumberInput
              label={label}
              variables
              value={check[name]}
              onChange={(value) => {
                change({ check: { ...check, [name]: value ?? 0 } });
              }}
            />
          );
        return (
          <>
            <Section footer="An unhealthy replica restarts. A deployment succeeds once its replicas are healthy.">
              <Choice
                label="Check"
                options={kinds}
                value={check?.type}
                onChange={(type) => {
                  const { interval_seconds, timeout_seconds, retries, start_period_seconds } =
                    check ?? timing;
                  const kept = { interval_seconds, timeout_seconds, retries, start_period_seconds };
                  change({
                    check:
                      type === undefined
                        ? null
                        : type === "http"
                          ? { type, port: 80, path: "/", ...kept }
                          : { type, command: [""], ...kept },
                  });
                }}
              />
              {check?.type === "http" ? (
                <NumberInput
                  label="Port"
                  variables
                  value={check.port}
                  onChange={(port) => {
                    change({ check: { ...check, port: port ?? 0 } });
                  }}
                />
              ) : null}
              {check?.type === "http" ? (
                <Input
                  label="Path"
                  placeholder="/"
                  value={check.path}
                  onChangeText={(text) => {
                    change({ check: { ...check, path: text.trim() } });
                  }}
                />
              ) : null}
            </Section>
            {check?.type === "command" ? (
              <Section
                title="Command"
                footer="It runs in the container and passes by exiting with 0. No shell reads it."
              >
                {argumentRows(
                  check.command,
                  (command) => {
                    change({ check: { ...check, command } });
                  },
                  "Program",
                  1,
                )}
              </Section>
            ) : null}
            {check === null ? null : (
              <Section title="Timing" footer="Failures in the time to start don’t count.">
                {count("interval_seconds", "Seconds between checks")}
                {count("timeout_seconds", "Seconds before a check fails")}
                {count("retries", "Failures before it’s unhealthy")}
                {count("start_period_seconds", "Seconds to start")}
              </Section>
            )}
          </>
        );
      }}
    </Form>
  );
}

/** The services one waits for at each deployment. */
export function Startup({ service, ...context }: ServicePartProps) {
  const saved = { after: service.depends_on ?? [] };
  const others = (context.spec.services ?? []).filter(({ name }) => name !== service.name);
  return (
    <Form
      {...context}
      noun="startup order"
      saved={saved}
      empty={saved}
      valid={() => true}
      edit={({ after }) => ({ service: service.name, part: "depends-on", body: { value: after } })}
    >
      {({ after }, change) => (
        <Section
          title="Starts after"
          footer={
            others.length === 0
              ? "The application has no other service."
              : "It waits until these are healthy, or running if they have no health check."
          }
        >
          {others.map(({ name }) => (
            <Toggle
              key={name}
              title={name}
              value={after.includes(name)}
              onChange={(waits) => {
                change({ after: waits ? [...after, name] : after.filter((item) => item !== name) });
              }}
            />
          ))}
        </Section>
      )}
    </Form>
  );
}
