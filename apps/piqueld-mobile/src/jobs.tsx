import type { Schemas } from "@piqueld/client";
import { router } from "expo-router";

import { argumentRows } from "./arguments.tsx";
import { NEW } from "./browse.tsx";
import type { Configuration } from "./commands.ts";
import { Choice, Items, NumberInput, useSave, type PartProps } from "./config.tsx";
import { SecretFiles } from "./files.tsx";
import { Pairs } from "./process.tsx";
import { Button, Input, Section, Toggle } from "./ui.tsx";

const access = { "Read-only": "read-only", "Can write": "exclusive" } as const;

const replace = (value: Schemas["Job"][]): Configuration => ({ part: "jobs", body: { value } });

/** The commands a deployment runs to completion, in order, before it replaces anything. */
export function Jobs(props: PartProps) {
  const { at, path } = props;
  const { jobs = [], services = [] } = props.spec;
  const job = jobs[Number(at[0])];
  const own =
    job === undefined
      ? []
      : [
          <Pairs
            key="environment"
            {...props}
            title="Environment variables"
            noun="variable"
            footer="For this job only, beside those of its service."
            removal="Later runs go without it."
            path={`${path}/${at[0] ?? ""}/environment`}
            at={at.slice(2)}
            values={job.environment ?? {}}
            edit={(environment) =>
              replace(jobs.map((other) => (other === job ? { ...job, environment } : other)))
            }
          />,
          <SecretFiles
            key="secrets"
            {...props}
            title="Secret files"
            path={`${path}/${at[0] ?? ""}/secrets`}
            at={at.slice(2)}
            mounts={job.secrets ?? []}
            edit={(secrets) =>
              replace(jobs.map((other) => (other === job ? { ...job, secrets } : other)))
            }
          />,
        ];
  if (at.length > 1) return own.find(({ key }) => key === at[1]);
  return (
    <>
      <Items<Schemas["Job"]>
        {...props}
        title="Before each deployment"
        noun="job"
        footer="Jobs run in this order. If one fails, the deployment stops and the running version stays."
        items={jobs}
        row={({ name, service, command, timeout_seconds }) => ({
          title: name,
          detail: `${command.join(" ")}\nin ${service}`,
          value: `${String(timeout_seconds)}s timeout`,
        })}
        empty={{
          name: "",
          service: services[0]?.name ?? "",
          command: [""],
          run: "before-rollout",
          timeout_seconds: 300,
          volume_access: "read-only",
          stop_service: false,
        }}
        valid={({ name, service, command, timeout_seconds }) =>
          name !== "" && service !== "" && (command[0] ?? "").trim() !== "" && timeout_seconds > 0
        }
        edit={replace}
        removal="Later deployments skip it."
      >
        {({ name, service, command, timeout_seconds, volume_access, stop_service }, change) => (
          <>
            <Section footer="It runs in the service’s image, with its environment, secrets and volumes.">
              <Input
                label="Name"
                placeholder="migrate"
                value={name}
                onChangeText={(text) => {
                  change({ name: text.trim() });
                }}
              />
              <Choice
                label="Service"
                options={Object.fromEntries(services.map((item) => [item.name, item.name]))}
                value={service}
                onChange={(value) => {
                  change({ service: value });
                }}
              />
              <NumberInput
                label="Seconds before it’s stopped"
                placeholder="300"
                value={timeout_seconds}
                onChange={(value) => {
                  change({ timeout_seconds: value ?? 0 });
                }}
              />
            </Section>
            <Section
              title="Command"
              footer="One argument per field: spaces are literal, and no shell reads them."
            >
              {argumentRows(
                command,
                (values) => {
                  change({ command: values });
                },
                "Program",
                1,
              )}
            </Section>
            <Section
              title="While it runs"
              footer={
                volume_access === "exclusive"
                  ? "Every service that uses the volumes it can write to stops until the deployment finishes."
                  : "The running version keeps serving, unless you stop it."
              }
            >
              <Choice
                label="Volumes"
                options={access}
                value={volume_access}
                onChange={(value) => {
                  change({ volume_access: value });
                }}
              />
              <Toggle
                title="Stop the service first"
                detail="For changes its running version couldn’t cope with"
                value={stop_service}
                onChange={(value) => {
                  change({ stop_service: value });
                }}
              />
            </Section>
          </>
        )}
      </Items>
      {at[0] === undefined || at[0] === NEW ? null : own}
      {job === undefined ? null : <Earlier {...props} job={job} />}
    </>
  );
}

/** A button that runs a job before the one it follows. */
function Earlier({ job, ...context }: PartProps & { job: Schemas["Job"] }) {
  const { pending, save } = useSave(context);
  const jobs = context.spec.jobs ?? [];
  const previous = jobs[jobs.indexOf(job) - 1];
  if (previous === undefined) return null;
  return (
    <Section>
      <Button
        title={`Run before ${previous.name}`}
        disabled={pending}
        onPress={() => {
          save({
            title: `Run ${job.name} before ${previous.name}?`,
            verb: "Move",
            edit: replace(
              jobs.map((other) => (other === job ? previous : other === previous ? job : other)),
            ),
            done: () => {
              router.back();
            },
          });
        }}
      />
    </Section>
  );
}
