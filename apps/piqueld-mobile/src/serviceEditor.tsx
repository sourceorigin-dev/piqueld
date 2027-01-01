import { useState } from "react";
import { Alert, Keyboard } from "react-native";

import { useChange } from "./change.ts";
import { saveService, type Target, type ServiceEdit } from "./commands.ts";
import { Menu } from "./filters.tsx";
import { Editor, Input } from "./integration.tsx";
import type { Service } from "./manifest.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { Button, Row } from "./ui.tsx";

interface Props {
  profile: ViewProfile;
  application: Target["application"];
  service: Service;
}
const fields = ["Replicas", "Image", "Resource limits", "Rollout"] as const;
type Field = (typeof fields)[number];

export function ServiceEditor(props: Props) {
  const { service } = props;
  return (
    <Editor title={service.title} detail={service.detail} value={service.value ?? ""}>
      <Edit {...props} />
    </Editor>
  );
}

function Edit(props: Props) {
  const { service } = props;
  const choices = fields.filter(
    (field) =>
      (field !== "Replicas" || service.replicas !== undefined) &&
      (field !== "Image" || service.image !== undefined),
  );
  const [field, select] = useState<Field>(choices[0] ?? "Resource limits");
  return (
    <>
      <Menu label="Edit" choices={choices} value={field} onChange={select} />
      <Draft key={field} field={field} {...props} />
    </>
  );
}

const orders = ["Default", "Start first", "Stop first"] as const;
function positive(value: string, max = Number.MAX_SAFE_INTEGER) {
  return value === "" || (/^[0-9]+$/.test(value) && Number(value) > 0 && Number(value) <= max);
}

function Draft({ profile, application, service, field }: Props & { field: Field }) {
  const { pending, confirm } = useChange(profile);
  const { limits, rollout } = service;
  const image = field === "Image";
  const [text, setText] = useState(image ? (service.image ?? "") : String(service.replicas ?? 1));
  const [cpu, setCPU] = useState(String(limits?.cpu_millis ?? ""));
  const bytes = limits?.memory_bytes;
  const mib = 1024 * 1024;
  const unit = typeof bytes === "number" && bytes % mib !== 0 ? "bytes" : "MiB";
  const scale = unit === "bytes" ? 1 : mib;
  const original = typeof bytes === "number" ? String(bytes / scale) : "";
  const [memory, setMemory] = useState(original);
  const [seconds, setSeconds] = useState(String(rollout?.monitor_seconds ?? ""));
  const [order, setOrder] = useState<(typeof orders)[number]>(
    rollout?.order === "stop-first"
      ? "Stop first"
      : rollout?.order === "start-first"
        ? "Start first"
        : "Default",
  );
  function review(value: ServiceEdit, from: string, to: string, valid: boolean) {
    return (
      <Button
        title="Review change"
        disabled={pending || !valid || from === to}
        onPress={() => {
          Keyboard.dismiss();
          confirm(
            "Save " + application.name + " / " + service.title + "?",
            [
              "Revision " + String(application.generation) + " • " + field,
              from + " → " + to,
              "Updates the shared manifest without deploying. A future Git update can replace this change.",
            ].join("\n\n"),
            "Save",
            false,
            (client, current, key, signal) =>
              saveService(client, current, application, service.title, value, key, signal),
            (generation) => {
              Alert.alert(
                "Revision " + String(generation) + " saved",
                "Open an environment to deploy it when ready.",
              );
            },
          );
        }}
      />
    );
  }
  const template = (
    <Row
      title="Edit in TOML"
      detail="These settings contain a template or a value outside the editor’s numeric range."
    />
  );
  if (field === "Resource limits") {
    if (
      typeof limits?.cpu_millis === "string" ||
      typeof limits?.memory_bytes === "string" ||
      !Number.isSafeInteger(limits?.memory_bytes ?? 0)
    )
      return template;
    const valid = positive(cpu, 1048576) && positive(memory, Number.MAX_SAFE_INTEGER / scale);
    const label = (c: string, m: string) =>
      [c === "" ? "No CPU limit" : c + " mCPU", m === "" ? "No memory limit" : m + " " + unit].join(
        " • ",
      );
    const value =
      cpu === "" && memory === ""
        ? null
        : {
            cpu_millis: cpu === "" ? null : Number(cpu),
            memory_bytes: memory === "" ? null : Number(memory) * scale,
          };
    return (
      <>
        <Input
          label="CPU per replica (mCPU)"
          keyboardType="number-pad"
          value={cpu}
          onChangeText={setCPU}
          placeholder="No limit"
        />
        <Input
          label={"Memory per replica (" + unit + ")"}
          keyboardType="number-pad"
          value={memory}
          onChangeText={setMemory}
          placeholder="No limit"
        />
        <Row
          title={valid && memory !== "" ? memory + " " + unit + " per replica" : "Per replica"}
          detail={
            valid
              ? "500 mCPU is half a core. Leave a field blank to remove its limit."
              : "Use positive whole numbers, up to 1,048,576 mCPU."
          }
        />
        {review(
          { limits: value },
          label(String(limits?.cpu_millis ?? ""), original),
          label(cpu, memory),
          valid,
        )}
      </>
    );
  }
  if (field === "Rollout") {
    const previous = rollout?.order ?? null;
    if (
      (previous !== null && previous !== "start-first" && previous !== "stop-first") ||
      typeof rollout?.monitor_seconds === "string"
    )
      return template;
    const next = {
      order: order === "Default" ? null : order === "Start first" ? "start-first" : "stop-first",
      monitor_seconds: seconds === "" ? null : Number(seconds),
    };
    const describe = (which: string | null, time: number | null) =>
      [which ?? "Default", time === null ? "Default (30 s)" : String(time) + " s"].join(" • ");
    return (
      <>
        <Menu label="Order" choices={orders} value={order} onChange={setOrder} />
        <Input
          label="Monitor window (1–3,600 seconds)"
          placeholder="Default (30 s)"
          value={seconds}
          onChangeText={setSeconds}
          keyboardType="number-pad"
        />
        <Row
          title={order}
          detail={
            order === "Default"
              ? "Docker stops the old replica first for writable volumes or telemetry receivers. Other services start first."
              : order === "Start first"
                ? "Both versions run together briefly. Check that sharing storage is safe."
                : "The old replica stops before its replacement starts. A single replica will have downtime."
          }
        />
        {review(
          { rollout: next },
          describe(previous, rollout?.monitor_seconds ?? null),
          describe(next.order, next.monitor_seconds),
          positive(seconds, 3600),
        )}
      </>
    );
  }
  const input = text.trim();
  return (
    <>
      <Input
        label={image ? "Container image" : "Replicas (1–100)"}
        keyboardType={image ? "url" : "number-pad"}
        value={text}
        onChangeText={setText}
      />
      {review(
        image ? input : Number(input),
        String(image ? service.image : service.replicas),
        input,
        input !== "" && (image ? !input.includes("${{") : positive(input, 100)),
      )}
    </>
  );
}
