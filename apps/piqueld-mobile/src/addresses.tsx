import { router } from "expo-router";
import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Alert } from "react-native";

import { Read } from "./browse.tsx";
import { Editor, Input, readResult, useIntegration, type Connection } from "./integration.tsx";
import { Button, Row, Section } from "./ui.tsx";

export function Addresses({ profile }: Connection) {
  const { editable } = useIntegration(profile);
  return (
    <>
      <Read<Schemas["Addresses"]>
        profile={profile}
        sensitive
        resource="addresses"
        label="addresses"
        sample={() => ({
          public_url: "https://console.example.com",
          public_url_source: "changed",
          public_traffic: "direct",
          mcp_hostname_source: "changed",
          mcp_hostname: "mcp.example.com",
          webhook_hostname: "git.example.com",
          webhook_hostname_source: "changed",
        })}
        load={(client, signal) =>
          readResult(settle(client.GET("/api/v1/system/addresses", { signal })))
        }
      >
        {(data) => (
          <Section title="Addresses">
            <Row
              title="Dashboard"
              icon="globe"
              detail={data.public_url}
              value={data.public_traffic ?? "Unknown"}
            />
            {data.dashboard_move !== undefined && data.dashboard_move !== null ? (
              <Row
                title="Move pending"
                detail={
                  "An administrator must sign in at " +
                  data.dashboard_move.to +
                  " with a new passkey."
                }
              />
            ) : (
              editable &&
              data.public_url_source !== "configured" && (
                <Row
                  title="Move dashboard"
                  detail="Check the destination before restarting"
                  onPress={() => {
                    router.push({
                      pathname: "/profiles/[profile]/move",
                      params: { profile: profile.id },
                    });
                  }}
                />
              )
            )}
            <Hostname profile={profile} data={data} kind="MCP" key={data.mcp_hostname ?? "mcp"} />
            <Hostname
              profile={profile}
              data={data}
              kind="GitHub pushes"
              key={data.webhook_hostname ?? "push"}
            />
          </Section>
        )}
      </Read>
      <Read<Schemas["PublicDns"]>
        profile={profile}
        sensitive
        resource="public-dns"
        label="public DNS"
        sample={() => ({
          source: "changed",
          addresses: ["203.0.113.24"],
          candidates: [{ address: "203.0.113.24", scope: "public" }],
          public_traffic: "direct",
        })}
        load={(client, signal) =>
          readResult(settle(client.GET("/api/v1/system/public-dns", { signal })))
        }
      >
        {(data) => <PublicDNS key={data.addresses.join(",")} profile={profile} data={data} />}
      </Read>
    </>
  );
}

const followUp: Record<Schemas["GithubAppFollowUp"], string> = {
  none: "",
  update_webhook_url: "Update the connected GitHub App’s webhook URL on GitHub.",
  enable_webhook: "Enable webhook delivery on the connected GitHub App.",
  configured_webhook: "Review the webhook URL in the configured GitHub App.",
};
function effect({ restart, github_app }: Schemas["AddressesChange"]) {
  return [
    restart ? "The daemon will restart. Reconnect after it comes back." : "No restart needed.",
    followUp[github_app ?? "none"],
  ]
    .filter(Boolean)
    .join("\n");
}

function Hostname({
  profile,
  data,
  kind,
}: Connection & { data: Schemas["Addresses"]; kind: "MCP" | "GitHub pushes" }) {
  const { pending, editable, save, preview } = useIntegration(profile);
  const mcp = kind === "MCP";
  const current = mcp ? data.mcp_hostname : data.webhook_hostname;
  const source = mcp ? data.mcp_hostname_source : data.webhook_hostname_source;
  const [draft, setDraft] = useState(current ?? "");
  const hostname = draft.trim().toLowerCase();
  const url = "https://" + hostname + (mcp ? "" : "/hooks/github");
  function done(change: Schemas["AddressesChange"]) {
    Alert.alert("Hostname saved", effect(change));
  }
  return (
    <Editor title={kind} value={source ?? "default"} detail={current ?? "No public hostname"}>
      {editable && source !== "configured" && (
        <>
          <Input
            label="Public hostname"
            keyboardType="url"
            editable={!pending}
            value={draft}
            onChangeText={setDraft}
          />
          {!mcp && (
            <Button
              title="Check hostname"
              disabled={pending || hostname === ""}
              onPress={() => {
                preview(
                  (client, signal) =>
                    settle(
                      client.POST("/api/v1/system/addresses/webhook/check", {
                        body: { hostname },
                        signal,
                      }),
                    ),
                  (change) => {
                    Alert.alert("Webhook preview", url + "\n" + effect(change));
                  },
                  {
                    addresses: data,
                    restart: hostname !== current,
                    github_app: "update_webhook_url",
                  },
                );
              }}
            />
          )}
          <Button
            primary
            title="Save hostname"
            disabled={pending || hostname === "" || hostname === current}
            onPress={() => {
              save(
                "Change " + kind + "?",
                url +
                  "\nThe daemon will restart. " +
                  (mcp
                    ? "Agents on the internet can reach the public MCP endpoint."
                    : "Update the GitHub App’s webhook URL on GitHub too."),
                "Save",
                false,
                (client, signal) =>
                  settle(
                    client.PUT(
                      mcp ? "/api/v1/system/addresses/mcp" : "/api/v1/system/addresses/webhook",
                      { body: { hostname }, signal },
                    ),
                  ),
                done,
              );
            }}
          />
          {typeof current === "string" && (
            <Button
              destructive
              title="Remove public hostname"
              disabled={pending}
              onPress={() => {
                save(
                  "Remove " + current + "?",
                  "The daemon will restart. " +
                    (mcp
                      ? "Public MCP clients will lose access."
                      : "Deployments relying on GitHub webhooks will stop following pushes."),
                  "Remove",
                  true,
                  (client, signal) =>
                    settle(
                      client.DELETE(
                        mcp ? "/api/v1/system/addresses/mcp" : "/api/v1/system/addresses/webhook",
                        { signal },
                      ),
                    ),
                  done,
                );
              }}
            />
          )}
        </>
      )}
    </Editor>
  );
}

function PublicDNS({ profile, data }: Connection & { data: Schemas["PublicDns"] }) {
  const { pending, editable, save, preview } = useIntegration(profile);
  const [draft, setDraft] = useState(data.addresses.join("\n"));
  const [plan, show] = useState<Schemas["PublicDnsPreview"]>();
  const addresses = draft.split(/[\s,]+/).filter(Boolean);
  const manual = "Existing records stay in place. You’ll manage them yourself.";
  const canEdit = editable && data.source !== "configured";
  const done = () => {
    show(undefined);
    Alert.alert("Public addresses updated");
  };
  return (
    <Section>
      <Editor
        title="Public DNS"
        detail={data.addresses.length > 0 ? data.addresses.join(", ") : "Manual records"}
        value={data.source}
      >
        {data.candidates.map((item) => (
          <Row
            key={item.address}
            title={item.address}
            value={item.scope}
            detail="Detected address"
          />
        ))}
        {Array.isArray(data.overridden) && (
          <Row title="Overridden addresses" detail={data.overridden.join(", ")} />
        )}
        {canEdit && (
          <Input
            label="IPv4 or IPv6 addresses"
            multiline
            editable={!pending}
            value={draft}
            onChangeText={(text) => {
              setDraft(text);
              show(undefined);
            }}
          />
        )}
        {editable && (
          <Button
            title="Preview DNS records"
            disabled={pending}
            onPress={() => {
              preview(
                (client, signal) =>
                  settle(
                    client.POST("/api/v1/system/public-dns/addresses/check", {
                      body: { addresses },
                      signal,
                    }),
                  ),
                show,
                {
                  addresses,
                  public_traffic: data.public_traffic,
                  hostnames: [
                    {
                      hostname: "shop.example.com",
                      serves: "route",
                      current: data.addresses,
                      desired: addresses,
                      change:
                        addresses.length === 0
                          ? "manual"
                          : addresses.join() === data.addresses.join()
                            ? "unchanged"
                            : "update",
                      message: "Sample DNS record",
                    },
                  ],
                },
              );
            }}
          />
        )}
        {plan !== undefined && (
          <>
            {plan.warnings?.map((warning) => (
              <Row key={warning} tone="warn" title={warning} />
            ))}
            {(plan.hidden ?? 0) > 0 && <Row title="Hidden hostnames" value={String(plan.hidden)} />}
            {plan.hostnames.length === 0 && <Row title="No visible records" />}
            {plan.hostnames.map((record) => (
              <Row
                key={record.hostname}
                title={record.hostname}
                value={record.change}
                detail={[
                  record.message,
                  (record.current ?? []).join(", ") +
                    " → " +
                    (record.desired?.length === 0
                      ? "Manual"
                      : (record.desired?.join(", ") ?? "Manual")),
                ].join("\n")}
              />
            ))}
            {canEdit && (
              <Button
                primary
                title="Save addresses"
                disabled={pending}
                onPress={() => {
                  save(
                    "Save public addresses?",
                    addresses.length === 0
                      ? manual
                      : "Managed direct routes and public endpoints will point at " +
                          addresses.join(", ") +
                          ".",
                    "Save",
                    true,
                    (client, signal) =>
                      settle(
                        client.PUT("/api/v1/system/public-dns/addresses", {
                          signal,
                          body: { addresses },
                        }),
                      ),
                    done,
                  );
                }}
              />
            )}
          </>
        )}
        {canEdit && data.source === "changed" && (
          <Button
            destructive
            title="Reset addresses"
            disabled={pending}
            onPress={() => {
              save(
                "Reset public addresses?",
                manual,
                "Reset",
                true,
                (client, signal) =>
                  settle(client.DELETE("/api/v1/system/public-dns/addresses", { signal })),
                done,
              );
            }}
          />
        )}
      </Editor>
    </Section>
  );
}
