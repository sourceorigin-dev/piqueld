import { router, Stack } from "expo-router";
import { useState, type ReactNode } from "react";
import { Modal } from "react-native";
import type { Schemas } from "@piqueld/client";

import { askName } from "./askName.ts";
import { Unavailable, useItem } from "./browse.tsx";
import type { Confirmation } from "./change.ts";
import type { ServiceSetting } from "./commands.ts";
import {
  Choice,
  NumberInput,
  useSave,
  type Configured,
  type PartProps,
  type ServicePartProps,
} from "./config.tsx";
import { Files, Secrets } from "./files.tsx";
import { Security, Telemetry } from "./hardening.tsx";
import { describeCheck, Health, Startup } from "./health.tsx";
import type { Service } from "./manifest.tsx";
import { Environment, Process } from "./process.tsx";
import { Input, Button, Row, Screen, Section } from "./ui.tsx";
import { SourceForm } from "./source.tsx";
import { Mounts } from "./volumes.tsx";

interface Props extends Configured {
  service: Service;
}

interface SettingProps extends Props {
  saved: Schemas["Service"];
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
      <Replicas {...props} saved={saved} />
      <Limits {...props} saved={saved} />
      <Rollout {...props} saved={saved} />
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
  setting,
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
  setting: ServiceSetting;
}) {
  const [saved, setSaved] = useState(from);
  const { pending, save } = useSave(context, saved !== to);
  return (
    <>
      <Section title={title} {...(footer === undefined ? {} : { footer })}>
        {children}
      </Section>
      {saved === to ? null : (
        <Section>
          <Button
            primary
            title={`Save ${title.toLowerCase()}`}
            disabled={pending || !valid}
            onPress={() => {
              save({
                title: `Change ${title.toLowerCase()} of ${service.title}?`,
                message: `${saved} → ${to}`,
                done: () => {
                  setSaved(to);
                },
                edit: { service: service.title, ...setting },
              });
            }}
          />
        </Section>
      )}
    </>
  );
}

/** A setting that is a number, or a variable such as `${{ vars.name }}`, or unset. */
type Amount = number | string | null;

/** Whether `value` is unset, a variable or a whole number from 1 to `max`. */
function allowed(value: Amount, max = Number.MAX_SAFE_INTEGER) {
  return typeof value === "string"
    ? value.includes("${{")
    : value === null || (value > 0 && value <= max);
}

function Replicas({ saved, ...props }: SettingProps) {
  const [value, edit] = useState<Amount>(saved.replicas);
  return (
    <Setting
      {...props}
      title="Replicas"
      footer="From 1 to 100 copies, or a variable such as ${{ vars.replicas }}."
      from={String(saved.replicas)}
      to={String(value ?? "")}
      setting={{ part: "replicas", body: { value: value ?? 1 } }}
      valid={value !== null && allowed(value, 100)}
    >
      <NumberInput label="Copies to run" variables value={value} onChange={edit} />
    </Setting>
  );
}

const MIB = 1024 * 1024;
/** The most CPU one replica can have, in thousandths of a core. */
const MAX_CPU = 1_048_576;

function Limits({ saved, ...props }: SettingProps) {
  const { cpu_millis = null, memory_bytes = null } = saved.resources ?? {};
  const unit = typeof memory_bytes === "number" && memory_bytes % MIB !== 0 ? "bytes" : "MiB";
  const scale = unit === "bytes" ? 1 : MIB;
  const size = typeof memory_bytes === "number" ? memory_bytes / scale : memory_bytes;
  const [cpu, setCPU] = useState<Amount>(cpu_millis);
  const [memory, setMemory] = useState<Amount>(size);
  const describe = (cpu: Amount, memory: Amount) =>
    [
      cpu === null ? "No CPU limit" : `${String(cpu)} mCPU`,
      memory === null
        ? "no memory limit"
        : `${String(memory)} ${typeof memory === "number" ? unit : "bytes"}`,
    ].join(", ");
  return (
    <Setting
      {...props}
      title="Resource limits"
      footer="For each replica. 500 mCPU is half a core. Leave a field empty for no limit. A variable gives the memory in bytes."
      from={describe(cpu_millis, size)}
      to={describe(cpu, memory)}
      setting={{
        part: "resources",
        body: {
          value:
            cpu === null && memory === null
              ? null
              : {
                  cpu_millis: cpu,
                  memory_bytes: typeof memory === "number" ? memory * scale : memory,
                },
        },
      }}
      valid={allowed(cpu, MAX_CPU) && allowed(memory, Number.MAX_SAFE_INTEGER / scale)}
    >
      <NumberInput
        label="CPU (mCPU)"
        placeholder="No limit"
        variables
        value={cpu}
        onChange={setCPU}
      />
      <NumberInput
        label={`Memory (${unit})`}
        placeholder="No limit"
        variables
        value={memory}
        onChange={setMemory}
      />
    </Setting>
  );
}

const orders = { Default: null, "Start first": "start-first", "Stop first": "stop-first" };
const effects: Record<string, string> = {
  "start-first": "Both versions run together briefly. Check that they can share storage.",
  "stop-first":
    "The old replica stops before its replacement starts, so a single replica has downtime.",
};

function Rollout({ saved, ...props }: SettingProps) {
  const { order: before = null, monitor_seconds = null } = saved.rollout ?? {};
  const [order, setOrder] = useState(before);
  const [seconds, setSeconds] = useState<Amount>(monitor_seconds);
  const options: Record<string, string | null> =
    before === null || before in effects ? orders : { ...orders, [before]: before };
  const describe = (order: string | null, time: Amount) =>
    `${order ?? "default"} order, watched for ${String(time ?? "the default 30")} seconds`;
  return (
    <Setting
      {...props}
      title="Rollout"
      footer={
        order === null
          ? "Services start the new replica first. Those with writable volumes or telemetry receivers stop the old one first."
          : (effects[order] ?? "The variable’s value decides.")
      }
      from={describe(before, monitor_seconds)}
      to={describe(order, seconds)}
      setting={{ part: "rollout", body: { value: { order, monitor_seconds: seconds } } }}
      valid={allowed(seconds, 3600)}
    >
      <Choice label="Order" options={options} value={order} onChange={setOrder} />
      <NumberInput
        label="Seconds to watch for failures (up to 3,600)"
        placeholder="30"
        variables
        value={seconds}
        onChange={setSeconds}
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
  const [review, present] = useState<Confirmation>();
  const cancel = () => {
    present(undefined);
  };
  const [name, setName] = useState("");
  const [image, setImage] = useState("");
  const { pending, save } = useSave(context, name !== "" || image !== "");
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
              present,
              done: () => {
                router.back();
              },
            });
          }}
        />
      </Section>
      {review !== undefined && (
        <Modal presentationStyle="pageSheet" onRequestClose={cancel}>
          <Screen>
            <Section title={review.title} footer={review.message} />
            <Section>
              <Button
                primary
                title={review.verb}
                onPress={() => {
                  cancel();
                  review.accept();
                }}
              />
            </Section>
            <Section>
              <Button title="Cancel" onPress={cancel} />
            </Section>
          </Screen>
        </Modal>
      )}
    </>
  );
}
