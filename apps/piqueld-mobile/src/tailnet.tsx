import { settle, type Schemas } from "@piqueld/client";
import * as WebBrowser from "expo-web-browser";
import { useState } from "react";
import { Alert } from "react-native";

import { Read } from "./browse.tsx";
import { readResult, useIntegration, type Connection } from "./integration.tsx";
import { refresh } from "./profileScreen.tsx";
import { dateTime } from "./time.ts";
import { toast } from "./toast.tsx";
import { reportFailure, Input, Button, Row, Section } from "./ui.tsx";

const states = {
  ready: { value: "Ready", tone: "ok" },
  pending: { value: "Pending", tone: "pending" },
  degraded: { value: "Degraded", tone: "warn" },
  blocked: { value: "Blocked", tone: "bad" },
  unconfigured: { value: "Not set up", tone: "muted" },
  disabled: { value: "Off", tone: "muted" },
} as const;

const names = {
  dashboard_node: "Dashboard node",
  apps_node: "Apps node",
  services: "Tailscale Services",
  token_bindings: "Token bindings",
};

/** The installation’s place on a tailnet: its nodes, and the client that signs them in. */
export function Tailnet({ profile }: Connection) {
  return (
    <Read<Schemas["TailscaleOverview"]>
      profile={profile}
      resource="tailscale"
      label="Tailscale"
      sample={() => ({
        dashboard: {
          enabled: true,
          healthy: true,
          public_url_matches: false,
          hostname: "console",
          state: "Running",
          message: "Private dashboard available",
          dns_name: "console.example.ts.net",
        },
        services: {
          source: "changed",
          configured: true,
          stored: true,
          oauth_client_id: "example-client",
          tag: "tag:piqueld",
          status: { healthy: true, message: "Credentials checked" },
        },
        capabilities: [
          { id: "apps_node", state: "ready", message: "Private routes available" },
          { id: "token_bindings", state: "ready", message: "Tailnet identity available" },
        ],
      })}
      load={(client, signal) =>
        readResult(settle(client.GET("/api/v1/system/tailscale", { signal })))
      }
      interval={({ capabilities }) =>
        capabilities.some((item) => item.state === "pending") ? 5000 : false
      }
    >
      {({ dashboard, services, capabilities }) => (
        <>
          <Login profile={profile} url={dashboard.login_url} name="dashboard" />
          <Login profile={profile} url={services.login_url} name="apps" />
          {capabilities.length > 0 && (
            <Section title="What works">
              {capabilities.map(({ id, state, message, next_step }) => (
                <Row
                  key={id}
                  title={names[id]}
                  {...states[state]}
                  detail={[message, next_step].filter(Boolean).join("\n")}
                />
              ))}
            </Section>
          )}
          <Node profile={profile} node={dashboard} key={dashboard.hostname ?? "node"} />
          <OAuth
            profile={profile}
            client={services}
            key={JSON.stringify([
              services.source,
              services.oauth_client_id,
              services.tag,
              services.stored,
            ])}
          />
        </>
      )}
    </Read>
  );
}

function Login({
  profile,
  url,
  name,
}: Connection & { url: string | null | undefined; name: string }) {
  if (
    url === null ||
    url === undefined ||
    !url.startsWith("https://login.tailscale.com/") ||
    profile.origin === undefined
  )
    return null;
  async function login(link: string) {
    try {
      await WebBrowser.openBrowserAsync(link);
      await refresh(profile.id);
    } catch {
      Alert.alert("Couldn’t open Tailscale", "Pull down to refresh and try again.");
    }
  }
  return (
    <Section footer="Tailscale waits for someone to approve this node.">
      <Button
        primary
        title={`Sign in the ${name} node`}
        onPress={() => {
          login(url).catch(reportFailure);
        }}
      />
    </Section>
  );
}

function Node({ profile, node }: Connection & { node: Schemas["TailnetStatus"] }) {
  const [hostname, setHostname] = useState(node.hostname ?? "");
  const { pending, editable, save } = useIntegration(profile, hostname !== (node.hostname ?? ""));
  const pinned = node.source === "configured";
  const name = hostname.trim();
  const absent = node.missing_program ?? undefined;
  const expires = node.certificate_expires_at_ms ?? undefined;
  return (
    <Section
      title="Dashboard node"
      footer={
        pinned
          ? "Set in the host configuration."
          : node.public_url_matches
            ? "You sign in at this node’s address. Move the dashboard before disconnecting it."
            : "Puts the dashboard on your tailnet under its own name."
      }
    >
      <Row
        title={node.dns_name ?? (node.enabled ? "Connecting" : "Not connected")}
        icon="network"
        {...(node.enabled
          ? { value: node.healthy ? "Online" : "Offline", tone: node.healthy ? "ok" : "warn" }
          : {})}
        detail={node.message}
      />
      {absent !== undefined && (
        <Row
          title={`${absent} is missing`}
          value="Blocked"
          tone="bad"
          detail="Install it on the host before connecting."
        />
      )}
      {expires !== undefined && <Row title="Certificate expires" value={dateTime(expires)} />}
      {editable && !pinned && absent === undefined && (
        <Input
          label="Node name"
          placeholder="console"
          value={hostname}
          onChangeText={setHostname}
        />
      )}
      {editable && !pinned && absent === undefined && (
        <Button
          title={node.enabled ? "Replace node" : "Connect node"}
          disabled={
            pending ||
            name === "" ||
            (node.healthy && (node.public_url_matches || name === node.hostname))
          }
          onPress={() => {
            save(
              "Connect dashboard node?",
              `Use ${name} on the tailnet. This replaces any saved node and leaves the sign-in address unchanged.`,
              "Connect",
              false,
              (client, signal) =>
                settle(client.PUT("/api/v1/system/tailnet", { signal, body: { hostname: name } })),
              ({ message }) => {
                toast(message);
              },
            );
          }}
        />
      )}
      {editable &&
        node.hostname !== undefined &&
        node.hostname !== null &&
        (!pinned || !node.enabled) &&
        !node.public_url_matches && (
          <Button
            title={node.enabled ? "Disconnect node" : "Forget saved node"}
            destructive
            disabled={pending}
            onPress={() => {
              save(
                "Remove dashboard node?",
                node.enabled
                  ? "Its address will stop answering. The node keeps its Tailscale login."
                  : "Forget the saved node. Its login stays on the host.",
                "Remove",
                true,
                (client, signal) => settle(client.DELETE("/api/v1/system/tailnet", { signal })),
                ({ message }) => {
                  toast(message);
                },
              );
            }}
          />
        )}
    </Section>
  );
}

function OAuth({
  profile,
  client,
}: Connection & { client: Schemas["TailnetServicesIntegration"] }) {
  const [id, setId] = useState(client.oauth_client_id ?? "");
  const [tag, setTag] = useState(client.tag ?? "");
  const [secret, setSecret] = useState("");
  const { pending, editable, save } = useIntegration(
    profile,
    id !== (client.oauth_client_id ?? "") || tag !== (client.tag ?? "") || secret !== "",
  );
  const pinned = client.source === "configured";
  const reuse = client.stored === true && client.oauth_client_id === id.trim();
  const unchanged = reuse && secret.trim() === "" && tag.trim() === (client.tag ?? "");
  return (
    <Section
      title="OAuth client"
      footer={
        pinned
          ? "Set in the host configuration."
          : "Creates Tailscale Services for private routes. With a tag, new nodes sign themselves in."
      }
    >
      <Row
        title={client.configured ? "Connected" : "Not set up"}
        icon="key"
        {...(client.status === undefined || client.status === null
          ? {}
          : {
              value: client.status.healthy ? "Healthy" : "Failed",
              tone: client.status.healthy ? "ok" : "bad",
              detail: client.status.message,
            })}
      />
      {editable && !pinned && <Input label="Client ID" value={id} onChangeText={setId} />}
      {editable && !pinned && (
        <Input
          label="Client secret"
          secureTextEntry
          placeholder={reuse ? "Keep the saved secret" : "Client secret"}
          value={secret}
          onChangeText={setSecret}
        />
      )}
      {editable && !pinned && (
        <Input
          label="Node tag (optional)"
          placeholder="tag:piqueld"
          value={tag}
          onChangeText={setTag}
        />
      )}
      {editable && !pinned && (
        <Button
          title="Check and save"
          disabled={pending || unchanged || id.trim() === "" || (!reuse && secret.trim() === "")}
          onPress={() => {
            save(
              "Save Tailscale client?",
              `Verify ${id.trim()} with Tailscale and use it immediately.`,
              "Save",
              false,
              (c, signal) =>
                settle(
                  c.PUT("/api/v1/system/tailnet-services", {
                    signal,
                    body: {
                      oauth_client_id: id.trim(),
                      ...(secret.trim() !== "" ? { oauth_client_secret: secret.trim() } : {}),
                      tag: tag.trim() === "" ? null : tag.trim(),
                    },
                  }),
                ),
              () => {
                setSecret("");
                toast("OAuth client saved");
              },
            );
          }}
        />
      )}
      {editable && client.stored === true && (
        <Button
          title="Remove saved client"
          destructive
          disabled={pending}
          onPress={() => {
            save(
              "Remove saved OAuth client?",
              pinned
                ? "The host configuration stays in effect."
                : "Existing nodes and Services remain. New nodes may need manual sign-in and new private ts.net routes won’t get Services.",
              "Remove",
              true,
              (c, signal) => settle(c.DELETE("/api/v1/system/tailnet-services", { signal })),
              "OAuth client removed",
            );
          }}
        />
      )}
    </Section>
  );
}
