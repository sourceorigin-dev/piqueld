import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Alert } from "react-native";

import { Read } from "./browse.tsx";
import { Menu } from "./filters.tsx";
import { Editor, Input, readResult, useIntegration, type Connection } from "./integration.tsx";
import { Button, Row, Section } from "./ui.tsx";

export function Collector({ profile }: Connection) {
  return (
    <Read<Schemas["TelemetryExport"]>
      profile={profile}
      sensitive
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
      {(data) => (
        <Section title="Telemetry collector">
          <Editor
            title={data.endpoint ?? "No external collector"}
            value={data.source ?? "default"}
            detail={
              data.unavailable === true
                ? "Collector unavailable"
                : data.headers === true
                  ? "Headers saved"
                  : "No headers"
            }
          >
            <Actions key={JSON.stringify(data)} profile={profile} data={data} />
          </Editor>
        </Section>
      )}
    </Read>
  );
}

const modes = ["Keep", "Replace", "Remove"] as const;
function Actions({ profile, data }: Connection & { data: Schemas["TelemetryExport"] }) {
  const { editable, pending, save } = useIntegration(profile);
  const [address, setAddress] = useState(data.endpoint ?? "");
  const [mode, setMode] = useState<(typeof modes)[number] | "None">(
    data.headers === true ? "Keep" : "None",
  );
  const [values, setValues] = useState([""]);
  const endpoint = address.trim();
  const pinned = data.source === "configured";
  const changed = endpoint !== data.endpoint;
  const keep = data.headers === true && mode === "Keep";
  const replace = mode === "Replace";
  const invalid =
    endpoint === "" ||
    (changed && keep) ||
    (replace && values.some((value) => !/^[^:\s]+:\s*\S/.test(value) || /[\r\n]/.test(value)));
  if (!editable)
    return <Row title="Read only" detail="Changing the collector requires settings:manage." />;
  function clear() {
    setMode(data.headers === true ? "Keep" : "None");
    setValues([""]);
  }
  return (
    <>
      {pinned ? (
        <Row title="Set in host configuration" />
      ) : (
        <>
          <Input
            label="OTLP gRPC endpoint"
            value={address}
            keyboardType="url"
            onChangeText={setAddress}
            placeholder="https://otel.example.com:4317"
          />
          <Row
            title="Headers"
            detail={
              changed && keep
                ? "Replace or remove saved headers to use another endpoint."
                : "One name: value pair per field. Saved headers stay private."
            }
          />
          <Menu
            label="Saved headers"
            choices={data.headers === true ? modes : ["None", "Replace"]}
            value={mode}
            onChange={(next) => {
              setMode(next);
              setValues([""]);
            }}
          />
          {replace && (
            <>
              {values.map((value, i) => (
                <Input
                  key={i}
                  label={"Header " + String(i + 1)}
                  placeholder="name: value"
                  secureTextEntry
                  textContentType="none"
                  value={value}
                  onChangeText={(next) => {
                    setValues(values.map((old, j) => (j === i ? next : old)));
                  }}
                />
              ))}
              <Button
                title="Add header"
                onPress={() => {
                  setValues([...values, ""]);
                }}
              />
              {values.length > 1 && (
                <Button
                  title="Remove last header"
                  onPress={() => {
                    setValues(values.slice(0, -1));
                  }}
                />
              )}
            </>
          )}
          <Button
            primary
            title="Test and save"
            disabled={pending || invalid}
            onPress={() => {
              save(
                "Export telemetry here?",
                endpoint +
                  "\nAfter a successful test, the collector receives installation telemetry, including application output. " +
                  (keep
                    ? "Keep the saved headers."
                    : replace
                      ? "Use the new headers."
                      : "Send without headers."),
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
                  clear();
                  Alert.alert("Collector saved");
                },
              );
            }}
          />
        </>
      )}
      {typeof data.endpoint === "string" && (
        <Button
          title="Send test"
          disabled={pending}
          onPress={() => {
            save(
              "Send a test log?",
              "Send a single test record to the active collector at " + String(data.endpoint) + ".",
              "Send",
              false,
              (client, signal) =>
                settle(client.POST("/api/v1/system/telemetry/export/test", { signal })),
              () => {
                Alert.alert("Test delivered");
              },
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
                : "Export to " +
                    String(data.endpoint) +
                    " stops immediately. Its saved headers will be removed.",
              "Remove",
              true,
              (client, signal) =>
                settle(client.DELETE("/api/v1/system/telemetry/export", { signal })),
              () => {
                clear();
                Alert.alert("Saved collector removed");
              },
            );
          }}
        />
      )}
    </>
  );
}
