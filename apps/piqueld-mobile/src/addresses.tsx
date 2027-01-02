import { settle, type Schemas } from "@piqueld/client";
import { router, Stack } from "expo-router";
import { useState } from "react";
import { Alert } from "react-native";

import { Read, useItem } from "./browse.tsx";
import { readResult, useIntegration, type Connection } from "./integration.tsx";
import { toast } from "./toast.tsx";
import { Input, Button, Row, Section } from "./ui.tsx";

/** Where the installation answers, and the addresses its DNS records point at. */
export function Addresses({ profile }: Connection) {
  const { item, open } = useItem();
  const { editable } = useIntegration(profile);
  const records = (
    <Read<Schemas["PublicDns"]>
      profile={profile}
      resource="public-dns"
      label="public addresses"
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
      {(data) =>
        item === undefined ? (
          <Section title="Public addresses" footer="Managed DNS records point here.">
            <Row
              title={data.addresses.length > 0 ? data.addresses.join("\n") : "Not managed"}
              icon="mappin.and.ellipse"
              hint="Shows and changes the addresses in DNS records"
              onPress={() => {
                open("public-dns");
              }}
            />
          </Section>
        ) : (
          <PublicDNS key={data.addresses.join(",")} profile={profile} data={data} />
        )
      }
    </Read>
  );
  if (item !== undefined)
    return (
      <>
        <Stack.Screen options={{ title: "Public addresses" }} />
        {records}
      </>
    );
  return (
    <>
      <Read<Schemas["Addresses"]>
        profile={profile}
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
          <>
            <Section
              title="Dashboard"
              {...(data.public_url_source === "configured"
                ? { footer: "Set in the host configuration." }
                : {})}
            >
              <Row title="Sign-in address" icon="globe" detail={data.public_url} />
              {data.dashboard_move !== undefined && data.dashboard_move !== null ? (
                <Row
                  title="Move pending"
                  value="Waiting"
                  tone="pending"
                  detail={`An administrator must sign in at ${data.dashboard_move.to} with a new passkey.`}
                />
              ) : (
                editable &&
                data.public_url_source !== "configured" && (
                  <Row
                    title="Move dashboard"
                    icon="arrow.right.arrow.left"
                    hint="Checks a new address before anything changes"
                    onPress={() => {
                      router.push({
                        pathname: "/profiles/[profile]/move",
                        params: { profile: profile.id },
                      });
                    }}
                  />
                )
              )}
            </Section>
            <Hostname profile={profile} data={data} mcp key={`mcp ${data.mcp_hostname ?? ""}`} />
            <Hostname
              profile={profile}
              data={data}
              mcp={false}
              key={`push ${data.webhook_hostname ?? ""}`}
            />
          </>
        )}
      </Read>
      {records}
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

/** The public hostname for agents, or for pushes from GitHub. */
function Hostname({
  profile,
  data,
  mcp,
}: Connection & { data: Schemas["Addresses"]; mcp: boolean }) {
  const title = mcp ? "Agents on the internet" : "Pushes from GitHub";
  const current = mcp ? data.mcp_hostname : data.webhook_hostname;
  const source = mcp ? data.mcp_hostname_source : data.webhook_hostname_source;
  const [draft, setDraft] = useState(current ?? "");
  const { pending, editable, save, check } = useIntegration(profile, draft !== (current ?? ""));
  const hostname = draft.trim().toLowerCase();
  const url = "https://" + hostname + (mcp ? "" : "/hooks/github");
  const path = mcp ? "/api/v1/system/addresses/mcp" : "/api/v1/system/addresses/webhook";
  function done(change: Schemas["AddressesChange"]) {
    Alert.alert("Hostname saved", effect(change));
  }
  if (!editable || source === "configured")
    return (
      <Section
        title={title}
        {...(source === "configured" ? { footer: "Set in the host configuration." } : {})}
      >
        <Row title={current ?? "No public hostname"} />
      </Section>
    );
  return (
    <Section
      title={title}
      footer={
        mcp
          ? "Agents reach the MCP endpoint at this hostname."
          : "GitHub delivers pushes to this hostname."
      }
    >
      <Input
        label="Public hostname"
        placeholder={mcp ? "mcp.example.com" : "git.example.com"}
        keyboardType="url"
        editable={!pending}
        value={draft}
        onChangeText={setDraft}
      />
      {hostname === "" || hostname === current ? null : (
        <>
          {!mcp && (
            <Button
              title="Check hostname"
              disabled={pending}
              onPress={() => {
                check(
                  (client, signal) =>
                    settle(
                      client.POST("/api/v1/system/addresses/webhook/check", {
                        body: { hostname },
                        signal,
                      }),
                    ),
                  (change) => {
                    Alert.alert("This hostname works", url + "\n" + effect(change));
                  },
                  { addresses: data, restart: true, github_app: "update_webhook_url" },
                );
              }}
            />
          )}
          <Button
            title="Save hostname"
            disabled={pending}
            onPress={() => {
              save(
                mcp ? "Change the MCP hostname?" : "Change the webhook hostname?",
                `${url}\nThe daemon will restart. ${
                  mcp
                    ? "Agents on the internet can reach the public MCP endpoint."
                    : "Update the GitHub App’s webhook URL on GitHub too."
                }`,
                "Save",
                false,
                (client, signal) => settle(client.PUT(path, { body: { hostname }, signal })),
                done,
              );
            }}
          />
        </>
      )}
      {typeof current === "string" && (
        <Button
          destructive
          title="Remove hostname"
          disabled={pending}
          onPress={() => {
            save(
              `Remove ${current}?`,
              `The daemon will restart. ${
                mcp
                  ? "Public MCP clients will lose access."
                  : "Deployments relying on GitHub webhooks will stop following pushes."
              }`,
              "Remove",
              true,
              (client, signal) => settle(client.DELETE(path, { signal })),
              done,
            );
          }}
        />
      )}
    </Section>
  );
}

function PublicDNS({ profile, data }: Connection & { data: Schemas["PublicDns"] }) {
  const saved = data.addresses.join("\n");
  const [draft, setDraft] = useState(saved);
  const { pending, editable, save, check } = useIntegration(profile, draft !== saved);
  const [plan, show] = useState<Schemas["PublicDnsPreview"]>();
  const addresses = draft.split(/[\s,]+/).filter(Boolean);
  const manual = "Existing records stay in place. You’ll manage them yourself.";
  const canEdit = editable && data.source !== "configured";
  const done = () => {
    show(undefined);
    toast("Public addresses updated");
  };
  return (
    <>
      <Section
        footer={
          data.source === "configured"
            ? "Set in the host configuration."
            : "One address per line. Leave it empty to manage the records yourself."
        }
      >
        {canEdit ? (
          <Input
            label="IPv4 or IPv6 addresses"
            placeholder="203.0.113.24"
            multiline
            editable={!pending}
            value={draft}
            onChangeText={(text) => {
              setDraft(text);
              show(undefined);
            }}
          />
        ) : (
          <Row title={data.addresses.length > 0 ? data.addresses.join("\n") : "Not managed"} />
        )}
        {Array.isArray(data.overridden) && (
          <Row title="Overridden by the host" detail={data.overridden.join(", ")} />
        )}
      </Section>
      {data.candidates.length === 0 ? null : (
        <Section title="Found on this host">
          {data.candidates.map(({ address, scope }) =>
            canEdit && !addresses.includes(address) ? (
              <Row
                key={address}
                title={address}
                value={scope}
                icon="plus.circle"
                hint="Adds this address"
                onPress={() => {
                  setDraft([...addresses, address].join("\n"));
                  show(undefined);
                }}
              />
            ) : (
              <Row key={address} title={address} value={scope} />
            ),
          )}
        </Section>
      )}
      {editable && plan === undefined && (
        <Section>
          <Button
            title="Preview DNS records"
            disabled={pending}
            onPress={() => {
              check(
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
        </Section>
      )}
      {plan !== undefined && (
        <>
          <Section title="DNS records after saving">
            {plan.warnings?.map((warning) => (
              <Row key={warning} tone="warn" value="Warning" title={warning} />
            ))}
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
            {(plan.hidden ?? 0) > 0 && (
              <Row title="Records you can’t see" value={String(plan.hidden)} />
            )}
          </Section>
          {canEdit && (
            <Section>
              <Button
                primary
                title="Save addresses"
                disabled={pending}
                onPress={() => {
                  save(
                    "Save public addresses?",
                    addresses.length === 0
                      ? manual
                      : `Managed direct routes and public endpoints will point at ${addresses.join(", ")}.`,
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
            </Section>
          )}
        </>
      )}
      {canEdit && data.source === "changed" && (
        <Section>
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
        </Section>
      )}
    </>
  );
}
