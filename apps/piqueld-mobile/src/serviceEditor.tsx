import { Stack } from "expo-router";
import { useState, type ReactNode } from "react";
import { Keyboard } from "react-native";

import { useChange } from "./change.ts";
import { saveService, type ServiceEdit, type Target } from "./commands.ts";
import { Menu } from "./filters.tsx";
import { Input } from "./integration.tsx";
import type { Service } from "./manifest.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { toast } from "./toast.tsx";
import { Button, Row, Section } from "./ui.tsx";

interface Props {
  profile: ViewProfile;
  application: Target["application"];
  service: Service;
}

/** One service’s saved settings. Saving one never deploys it. */
export function ServiceEditor(props: Props) {
  const { service } = props;
  return (
    <>
      <Stack.Screen options={{ title: service.title }} />
      {service.image === undefined ? (
        <Section title="Runs">
          <Row title={service.detail} />
        </Section>
      ) : (
        <Image {...props} image={service.image} />
      )}
      {service.replicas === undefined ? null : <Replicas {...props} replicas={service.replicas} />}
      <Limits {...props} />
      <Rollout {...props} />
    </>
  );
}

/** Fields that are saved together. The button appears once one differs. */
function Setting({
  profile,
  application,
  service,
  title,
  footer,
  from,
  to,
  value,
  valid = true,
  children,
}: Props & {
  title: string;
  footer?: string;
  /** What is saved now and what would be, as shown when confirming. */
  from: string;
  to: string;
  value: ServiceEdit;
  valid?: boolean;
  children: ReactNode;
}) {
  const { pending, confirm } = useChange(profile);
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
              Keyboard.dismiss();
              confirm(
                `Change ${title.toLowerCase()} of ${service.title}?`,
                `${from} → ${to}\n\nNothing deploys now. If the manifest comes from Git, its next update replaces this.`,
                "Save",
                false,
                (client, current, key, signal) =>
                  saveService(client, current, application, service.title, value, key, signal),
                (generation) => {
                  toast(`Saved revision ${String(generation)}. Deploy to apply it.`);
                },
              );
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

function Image({ image, ...props }: Props & { image: string }) {
  const [text, edit] = useState(image);
  const value = text.trim();
  return (
    <Setting
      {...props}
      title="Image"
      from={image}
      to={value}
      value={value}
      valid={value !== "" && !value.includes("${{")}
    >
      <Input label="Container image" keyboardType="url" value={text} onChangeText={edit} />
    </Setting>
  );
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
      value={Number(value)}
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
      <Row title="Edit in TOML" detail="The manifest uses a template or an unusual value here." />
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
      value={{
        limits:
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
      value={{
        rollout: {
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
