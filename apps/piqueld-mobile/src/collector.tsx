import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";

import { Read } from "./browse.tsx";
import { Menu } from "./filters.tsx";
import { readResult, SystemStatus, useIntegration, type Connection } from "./integration.tsx";
import { toast } from "./toast.tsx";
import { Input, Button, Row, Section } from "./ui.tsx";

/** Where logs, metrics and traces are sent, and whether they arrive. */
export function Collector({ profile }: Connection) {
  return (
    <>
      <SystemStatus profile={profile} label="telemetry delivery">
        {({ telemetry }) =>
          telemetry === undefined || telemetry.destinations.length === 0 ? null : (
            <Section title="Delivery">
              {telemetry.destinations.map((row, index) => (
                <Row
                  key={index}
                  title={row.endpoint}
                  value={row.failing ? "Failing" : row.connected === true ? "Connected" : "Idle"}
                  tone={row.failing ? "bad" : row.connected === true ? "ok" : "muted"}
                  detail={`${row.dropped.toLocaleString()} records dropped`}
                />
              ))}
            </Section>
          )
        }
      </SystemStatus>
      <Read<Schemas["TelemetryExport"]>
        profile={profile}
        resource="telemetry-export"
        label="telemetry collector"
        sample={() => ({
          endpoint: "https://otel.example.com:4317",
          source: "changed",
          headers: true,
          stored: true,
        })}
        load={(client, signal) =>
          readResult(settle(client.GET("/api/v1/system/telemetry/export", { signal })))
        }
      >
        {(data) => <Export key={JSON.stringify(data)} profile={profile} data={data} />}
      </Read>
    </>
  );
}

const modes = ["Keep saved", "Replace", "Remove"] as const;

function Export({ profile, data }: Connection & { data: Schemas["TelemetryExport"] }) {
  const initial = data.headers === true ? "Keep saved" : "None";
  const [address, setAddress] = useState(data.endpoint ?? "");
  const [mode, setMode] = useState<(typeof modes)[number] | "None">(initial);
  const [values, setValues] = useState([""]);
  const endpoint = address.trim();
  const pinned = data.source === "configured";
  const changed = endpoint !== (data.endpoint ?? "");
  const { editable, pending, save, check } = useIntegration(profile, changed || mode !== initial);
  const keep = data.headers === true && mode === "Keep saved";
  const replace = mode === "Replace";
  const invalid =
    endpoint === "" ||
    (changed && keep) ||
    (replace && values.some((value) => !/^[^:\s]+:\s*\S/.test(value) || /[\r\n]/.test(value)));
  return (
    <>
      <Section
        title="Your collector"
        footer={
          pinned
            ? "Set in the host configuration."
            : !editable
              ? "Changing the collector requires settings:manage."
              : changed && keep
                ? "Saved headers belong to the old endpoint. Replace or remove them."
                : replace
                  ? "Write each header as name: value. You can’t read them back."
                  : "Receives every application’s telemetry over OTLP gRPC."
        }
      >
        {data.unavailable === true ? (
          <Row title="Collector unavailable" value="Failing" tone="bad" />
        ) : null}
        {pinned || !editable ? (
          <Row title={data.endpoint ?? "No collector"} />
        ) : (
          <Input
            label="Endpoint"
            value={address}
            keyboardType="url"
            onChangeText={setAddress}
            placeholder="https://otel.example.com:4317"
          />
        )}
        {pinned || !editable ? null : (
          <Menu
            label="Headers"
            choices={data.headers === true ? modes : ["None", "Replace"]}
            value={mode}
            onChange={(next) => {
              setMode(next);
              setValues([""]);
            }}
          />
        )}
        {replace &&
          values.map((value, index) => (
            <Input
              key={index}
              label={`Header ${String(index + 1)}`}
              placeholder="name: value"
              secureTextEntry
              textContentType="none"
              value={value}
              onChangeText={(next) => {
                setValues(values.map((old, other) => (other === index ? next : old)));
              }}
            />
          ))}
        {replace && (
          <Button
            title="Add header"
            onPress={() => {
              setValues([...values, ""]);
            }}
          />
        )}
        {replace && values.length > 1 && (
          <Button
            title="Remove last header"
            onPress={() => {
              setValues(values.slice(0, -1));
            }}
          />
        )}
      </Section>
      {editable && !pinned && (changed || mode !== initial) && (
        <Section>
          <Button
            primary
            title="Test and save"
            disabled={pending || invalid}
            onPress={() => {
              save(
                "Export telemetry here?",
                `${endpoint}\nAfter a successful test, the collector receives installation telemetry, including application output. ${
                  keep
                    ? "Keep the saved headers."
                    : replace
                      ? "Use the new headers."
                      : "Send without headers."
                }`,
                "Save",
                false,
                (client, signal) =>
                  settle(
                    client.PUT("/api/v1/system/telemetry/export", {
                      signal,
                      body: {
                        endpoint,
                        ...(keep ? {} : { headers: replace ? values.join("\n") : "" }),
                      },
                    }),
                  ),
                () => {
                  setMode(initial);
                  setValues([""]);
                  toast("Collector saved");
                },
              );
            }}
          />
        </Section>
      )}
      {editable && (typeof data.endpoint === "string" || data.stored === true) && (
        <Section>
          {typeof data.endpoint === "string" && (
            <Button
              title="Send a test record"
              disabled={pending}
              onPress={() => {
                check(
                  (client, signal) =>
                    settle(client.POST("/api/v1/system/telemetry/export/test", { signal })),
                  () => {
                    toast("The collector accepted a record");
                  },
                  undefined,
                );
              }}
            />
          )}
          {data.stored === true && (
            <Button
              title="Remove saved collector"
              destructive
              disabled={pending}
              onPress={() => {
                save(
                  "Remove saved collector?",
                  pinned
                    ? "The configured collector remains active."
                    : `Export to ${String(data.endpoint)} stops immediately. Its saved headers will be removed.`,
                  "Remove",
                  true,
                  (client, signal) =>
                    settle(client.DELETE("/api/v1/system/telemetry/export", { signal })),
                  "Collector removed",
                );
              }}
            />
          )}
        </Section>
      )}
    </>
  );
}
