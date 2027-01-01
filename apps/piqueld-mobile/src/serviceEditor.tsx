import { router, Stack } from "expo-router";
import { useState, type ReactNode } from "react";
import type { Schemas } from "@piqueld/client";

import { askName } from "./askName.ts";
import { Unavailable, useItem } from "./browse.tsx";
import type { Configuration } from "./commands.ts";
import { useSave, type Configured, type PartProps, type ServicePartProps } from "./config.tsx";
import { Files, Secrets } from "./files.tsx";
import { Menu } from "./filters.tsx";
import { Security, Telemetry } from "./hardening.tsx";
import { describeCheck, Health, Startup } from "./health.tsx";
import type { Service } from "./manifest.tsx";
import { Environment, Process } from "./process.tsx";
import { Input, Button, Row, Section } from "./ui.tsx";
import { SourceForm } from "./source.tsx";
import { Mounts } from "./volumes.tsx";

interface Props extends Configured {
  service: Service;
}

function listed(names: string[], separator = "\n", none = "None") {
  return names.length === 0 ? none : names.join(separator);
}

/** The settings of a service with a screen of their own, and what its row says of them. */
const parts: Record<
  string,
  {
    title: string;
    summary: (service: Schemas["Service"]) => string;
    Part: (props: ServicePartProps) => ReactNode;
  }
> = {
  source: {
    title: "Source",
    summary: ({ source }) =>
      source.type === "image"
        ? source.image
        : source.repository === "self"
          ? "Built from the manifest’s repository"
          : `Built from ${source.repository.url}`,
    Part: SourceForm,
  },
  process: {
    title: "Command",
    summary: ({ command = [], arguments: values = [] }) =>
      listed([...command, ...values], " ", "The image’s own"),
    Part: Process,
  },
  environment: {
    title: "Environment variables",
    summary: ({ environment = {} }) => listed(Object.keys(environment)),
    Part: Environment,
  },
  mounts: {
    title: "Volume mounts",
    summary: ({ mounts = [] }) => listed(mounts.map(({ target }) => target)),
    Part: Mounts,
  },
  files: {
    title: "Files",
    summary: ({ files = [] }) => listed(files.map(({ target }) => target)),
    Part: Files,
  },
  secrets: {
    title: "Secret files",
    summary: ({ secrets = [] }) => listed(secrets.map(({ name }) => name)),
    Part: Secrets,
  },
  health: {
    title: "Health check",
    summary: ({ healthcheck }) => describeCheck(healthcheck),
    Part: Health,
  },
  startup: {
    title: "Starts after",
    summary: ({ depends_on = [] }) => listed(depends_on),
    Part: Startup,
  },
  security: {
    title: "Security",
    summary: ({ security }) =>
      listed(
        [
          typeof security?.user === "string" ? `Runs as ${security.user}` : "",
          security?.read_only_root === true ? "Read-only filesystem" : "",
          security?.drop_capabilities === true ? "No capabilities" : "",
          security?.no_new_privileges === true ? "No new privileges" : "",
        ].filter((limit) => limit !== ""),
        "\n",
        "The image’s own",
      ),
    Part: Security,
  },
  telemetry: {
    title: "Telemetry",
    summary: ({ receives_telemetry }) => (receives_telemetry ? "Receives it" : "Off"),
    Part: Telemetry,
  },
};

/** One service’s saved settings, or the part that is open. Saving one never deploys it. */
export function ServiceEditor({ path, at, editable, ...props }: Props & PartProps) {
  const { open } = useItem();
  const { service, spec } = props;
  const [name, ...within] = at;
  const saved = (spec.services ?? []).find((item) => item.name === service.title);
  if (saved === undefined) return <Unavailable />;
  if (name !== undefined) {
    const part = parts[name];
    if (part === undefined) return <Unavailable />;
    return (
      <>
        <Stack.Screen options={{ title: part.title }} />
        <part.Part
          {...props}
          service={saved}
          editable={editable}
          path={`${path}/${name}`}
          at={within}
        />
      </>
    );
  }
  return (
    <>
      <Stack.Screen options={{ title: service.title }} />
      <Section>
        {Object.entries(parts).map(([key, { title, summary }]) => (
          <Row
            key={key}
            title={title}
            detail={summary(saved)}
            onPress={() => {
              open(`${path}/${key}`);
            }}
          />
        ))}
      </Section>
      {service.replicas === undefined ? null : <Replicas {...props} replicas={service.replicas} />}
      <Limits {...props} />
      <Rollout {...props} />
      <Identity {...props} />
    </>
  );
}

/** Fields that are saved together. The button appears once one differs. */
function Setting({
  service,
  title,
  footer,
  from,
  to,
  part,
  body,
  valid = true,
  children,
  ...context
}: Props & {
  title: string;
  footer?: string;
  /** What is saved now and what would be, as shown when confirming. */
  from: string;
  to: string;
  valid?: boolean;
  children: ReactNode;
} & Omit<Extract<Configuration, { service: string }>, "service">) {
  const { pending, save } = useSave(context);
  return (
    <>
      <Section title={title} {...(footer === undefined ? {} : { footer })}>
        {children}
      </Section>
      {from === to ? null : (
        <Section>
          <Button
            primary
            title={`Save ${title.toLowerCase()}`}
            disabled={pending || !valid}
            onPress={() => {
              save({
                title: `Change ${title.toLowerCase()} of ${service.title}?`,
                message: `${from} → ${to}`,
                edit: { service: service.title, part, body } as Configuration,
              });
            }}
          />
        </Section>
      )}
    </>
  );
}

function positive(value: string, max = Number.MAX_SAFE_INTEGER) {
  return value === "" || (/^[0-9]+$/.test(value) && Number(value) > 0 && Number(value) <= max);
}

function Replicas({ replicas, ...props }: Props & { replicas: number }) {
  const [text, edit] = useState(String(replicas));
  const value = text.trim();
  return (
    <Setting
      {...props}
      title="Replicas"
      footer="From 1 to 100 copies."
      from={String(replicas)}
      to={value}
      part="replicas"
      body={{ value: Number(value) }}
      valid={value !== "" && positive(value, 100)}
    >
      <Input label="Copies to run" keyboardType="number-pad" value={text} onChangeText={edit} />
    </Setting>
  );
}

/** Stands for settings this editor can’t show as fields. */
function Template({ title }: { title: string }) {
  return (
    <Section title={title}>
      <Row title="Edit on the dashboard" detail="It uses a variable or an unusual value here." />
    </Section>
  );
}

const MIB = 1024 * 1024;
/** The most CPU one replica can have, in thousandths of a core. */
const MAX_CPU = 1_048_576;

function Limits(props: Props) {
  const { limits } = props.service;
  const bytes = limits?.memory_bytes;
  const unit = typeof bytes === "number" && bytes % MIB !== 0 ? "bytes" : "MiB";
  const scale = unit === "bytes" ? 1 : MIB;
  const saved = {
    cpu: String(limits?.cpu_millis ?? ""),
    memory: typeof bytes === "number" ? String(bytes / scale) : "",
  };
  const [cpu, setCPU] = useState(saved.cpu);
  const [memory, setMemory] = useState(saved.memory);
  if (
    typeof limits?.cpu_millis === "string" ||
    typeof bytes === "string" ||
    !Number.isSafeInteger(bytes ?? 0)
  )
    return <Template title="Resource limits" />;
  const describe = (limit: typeof saved) =>
    [
      limit.cpu === "" ? "No CPU limit" : `${limit.cpu} mCPU`,
      limit.memory === "" ? "no memory limit" : `${limit.memory} ${unit}`,
    ].join(", ");
  return (
    <Setting
      {...props}
      title="Resource limits"
      footer="For each replica. 500 mCPU is half a core. Leave a field empty for no limit."
      from={describe(saved)}
      to={describe({ cpu, memory })}
      part="resources"
      body={{
        value:
          cpu === "" && memory === ""
            ? null
            : {
                cpu_millis: cpu === "" ? null : Number(cpu),
                memory_bytes: memory === "" ? null : Number(memory) * scale,
              },
      }}
      valid={positive(cpu, MAX_CPU) && positive(memory, Number.MAX_SAFE_INTEGER / scale)}
    >
      <Input
        label="CPU (mCPU)"
        placeholder="No limit"
        keyboardType="number-pad"
        value={cpu}
        onChangeText={setCPU}
      />
      <Input
        label={`Memory (${unit})`}
        placeholder="No limit"
        keyboardType="number-pad"
        value={memory}
        onChangeText={setMemory}
      />
    </Setting>
  );
}

const orders = {
  Default: {
    value: null,
    effect:
      "Services start the new replica first. Those with writable volumes or telemetry receivers stop the old one first.",
  },
  "Start first": {
    value: "start-first",
    effect: "Both versions run together briefly. Check that they can share storage.",
  },
  "Stop first": {
    value: "stop-first",
    effect:
      "The old replica stops before its replacement starts, so a single replica has downtime.",
  },
} as const;
type Order = keyof typeof orders;

function Rollout(props: Props) {
  const { rollout } = props.service;
  const previous = rollout?.order ?? null;
  const known = (Object.keys(orders) as Order[]).find((name) => orders[name].value === previous);
  const monitor = rollout?.monitor_seconds ?? null;
  const [order, setOrder] = useState<Order>(known ?? "Default");
  const [seconds, setSeconds] = useState(String(monitor ?? ""));
  if (known === undefined || typeof monitor === "string") return <Template title="Rollout" />;
  const describe = (name: Order, time: string) =>
    `${name} order, watched for ${time === "" ? "the default 30" : time} seconds`;
  return (
    <Setting
      {...props}
      title="Rollout"
      footer={orders[order].effect}
      from={describe(known, String(monitor ?? ""))}
      to={describe(order, seconds)}
      part="rollout"
      body={{
        value: {
          order: orders[order].value,
          monitor_seconds: seconds === "" ? null : Number(seconds),
        },
      }}
      valid={positive(seconds, 3600)}
    >
      <Menu
        label="Order"
        choices={Object.keys(orders) as Order[]}
        value={order}
        onChange={setOrder}
      />
      <Input
        label="Seconds to watch for failures (up to 3,600)"
        placeholder="30"
        keyboardType="number-pad"
        value={seconds}
        onChangeText={setSeconds}
      />
    </Setting>
  );
}

/** Renames the service or removes it from the configuration. */
function Identity({ service, ...context }: Props) {
  const { pending, save } = useSave(context);
  const name = service.title;
  const done = () => {
    router.back();
  };
  return (
    <Section>
      <Button
        title="Rename service"
        disabled={pending}
        onPress={() => {
          askName(name, (value) => {
            save({
              title: `Rename ${name} to ${value}?`,
              message: "Routes, jobs, exports and startup dependencies follow the new name.",
              verb: "Rename",
              edit: { service: name, part: "name", body: { value } },
              done,
            });
          });
        }}
      />
      <Button
        title="Remove service"
        destructive
        disabled={pending}
        onPress={() => {
          save({
            title: `Remove ${name}?`,
            message: "Its routes, jobs and export go too. Its containers run until you deploy.",
            verb: "Remove",
            destructive: true,
            edit: { remove: name },
            done,
          });
        }}
      />
    </Section>
  );
}

/** The form for a service that runs an image. Its other settings come after. */
export function NewService(context: Configured) {
  const { pending, save } = useSave(context);
  const [name, setName] = useState("");
  const [image, setImage] = useState("");
  const service: Schemas["Service"] = {
    name: name.trim(),
    replicas: 1,
    receives_telemetry: false,
    source: { type: "image", image: image.trim() },
  };
  return (
    <>
      <Stack.Screen options={{ title: "New service" }} />
      <Section footer="Add its settings once it’s saved.">
        <Input label="Name" placeholder="web" value={name} onChangeText={setName} />
        <Input
          label="Container image"
          placeholder="nginx:alpine"
          keyboardType="url"
          value={image}
          onChangeText={setImage}
        />
      </Section>
      <Section>
        <Button
          primary
          title="Add service"
          disabled={pending || service.name === "" || image.trim() === ""}
          onPress={() => {
            save({
              title: `Add ${service.name}?`,
              message: `It runs one replica of ${image.trim()}.`,
              verb: "Add",
              edit: { add: service },
              done: () => {
                router.back();
              },
            });
          }}
        />
      </Section>
    </>
  );
}
