import { settle, type Schemas } from "@piqueld/client";
import * as WebBrowser from "expo-web-browser";
import { useState } from "react";
import { Alert } from "react-native";

import { Read } from "./browse.tsx";
import { Editor, Input, readResult, useIntegration, type Connection } from "./integration.tsx";
import { refresh } from "./profileScreen.tsx";
import { Button, Row, Section } from "./ui.tsx";

const names = {
  dashboard_node: "Dashboard node",
  apps_node: "Apps node",
  services: "Tailscale Services",
  token_bindings: "Token bindings",
};

export function Tailnet({ profile }: Connection) {
  return (
    <Read<Schemas["TailscaleOverview"]>
      profile={profile}
      sensitive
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
        <Section title="Tailscale">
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
          <Login profile={profile} url={dashboard.login_url} name="dashboard" />
          <Login profile={profile} url={services.login_url} name="apps" />
          {capabilities.length > 0 && (
            <Editor
              title="Capabilities"
              detail={`${capabilities.filter((item) => item.state === "ready").length.toString()} of ${capabilities.length.toString()} ready`}
            >
              {capabilities.map((item) => (
                <Row
                  key={item.id}
                  title={names[item.id]}
                  value={item.state}
                  tone={item.state === "ready" ? "ok" : item.state === "blocked" ? "bad" : "muted"}
                  detail={[item.message, item.next_step].filter(Boolean).join("\n")}
                />
              ))}
            </Editor>
          )}
        </Section>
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
      Alert.alert("Couldn’t open Tailscale", "Refresh Connections and try again.");
    }
  }
  return <Button title={"Sign in the " + name + " node"} onPress={() => void login(url)} />;
}

function Node({ profile, node }: Connection & { node: Schemas["TailnetStatus"] }) {
  const [hostname, setHostname] = useState(node.hostname ?? "");
  const { pending, editable, save } = useIntegration(profile);
  const pinned = node.source === "configured";
  const name = hostname.trim();
  return (
    <Editor title={node.dns_name ?? "Dashboard node"} value={node.state} detail={node.message}>
      {pinned && <Row title="Managed by host configuration" />}
      {node.missing_program !== undefined && node.missing_program !== null && (
        <Row
          title={"Missing " + node.missing_program}
          detail="Install it on the host before connecting."
        />
      )}
      {node.certificate_expires_at_ms !== null && node.certificate_expires_at_ms !== undefined && (
        <Row
          title="Certificate expires"
          detail={new Date(node.certificate_expires_at_ms).toLocaleString()}
        />
      )}
      {editable &&
        !pinned &&
        (node.missing_program === undefined || node.missing_program === null) && (
          <>
            <Input
              label="Dashboard node name"
              placeholder="console"
              value={hostname}
              onChangeText={setHostname}
            />
            <Button
              title="Connect dashboard node"
              disabled={pending || name === "" || (node.public_url_matches && node.healthy)}
              onPress={() => {
                save(
                  "Connect dashboard node?",
                  "Use " +
                    name +
                    " on the tailnet. This replaces any saved node and leaves the sign-in address unchanged.",
                  "Connect",
                  false,
                  (client, signal) =>
                    settle(
                      client.PUT("/api/v1/system/tailnet", { signal, body: { hostname: name } }),
                    ),
                  (result) => {
                    Alert.alert("Dashboard node", result.message);
                  },
                );
              }}
            />
          </>
        )}
      {editable &&
        node.hostname !== undefined &&
        node.hostname !== null &&
        (!pinned || !node.enabled) &&
        (node.public_url_matches ? (
          <Row
            title="This is the sign-in address"
            detail="Move the dashboard before disconnecting."
          />
        ) : (
          <Button
            title={node.enabled ? "Disconnect dashboard node" : "Forget saved node"}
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
                (result) => {
                  Alert.alert("Dashboard node", result.message);
                },
              );
            }}
          />
        ))}
    </Editor>
  );
}

function OAuth({
  profile,
  client,
}: Connection & { client: Schemas["TailnetServicesIntegration"] }) {
  const [id, setId] = useState(client.oauth_client_id ?? "");
  const [tag, setTag] = useState(client.tag ?? "");
  const [secret, setSecret] = useState("");
  const { pending, editable, save } = useIntegration(profile);
  const pinned = client.source === "configured";
  const reuse = client.stored === true && client.oauth_client_id === id.trim();
  return (
    <Editor
      title="OAuth client"
      value={pinned ? "Configured" : client.configured ? "Connected" : "Set up"}
      detail={client.status?.message ?? "Tailscale Services and node sign-in"}
    >
      {pinned && <Row title="Managed by host configuration" />}
      {editable && !pinned && (
        <>
          <Input label="Client ID" value={id} onChangeText={setId} />
          <Input
            label="Client secret"
            secureTextEntry
            placeholder={reuse ? "Keep saved secret" : "Client secret"}
            value={secret}
            onChangeText={setSecret}
          />
          <Input
            label="Node tag (optional)"
            placeholder="tag:piqueld"
            value={tag}
            onChangeText={setTag}
          />
          <Button
            title="Check and save client"
            disabled={pending || id.trim() === "" || (!reuse && secret.trim() === "")}
            onPress={() => {
              save(
                "Save Tailscale client?",
                "Verify " +
                  id.trim() +
                  " with Tailscale and use it immediately. With a tag, new nodes can sign in automatically.",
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
                  Alert.alert("OAuth client saved");
                },
              );
            }}
          />
        </>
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
              () => {
                setSecret("");
                Alert.alert("Saved client removed");
              },
            );
          }}
        />
      )}
    </Editor>
  );
}
