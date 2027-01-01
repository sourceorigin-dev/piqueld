import { settle, type Schemas } from "@piqueld/client";
import * as WebBrowser from "expo-web-browser";
import { useState } from "react";
import { Alert } from "react-native";

import { Read } from "./browse.tsx";
import { useChange } from "./change.ts";
import { DashboardLinks } from "./dashboard.tsx";
import { Editor, readResult, useIntegration, type Connection } from "./integration.tsx";
import { refresh } from "./profileScreen.tsx";
import { Button, Row, Section } from "./ui.tsx";

export function GitHub({ profile }: Connection) {
  return (
    <Read<Schemas["GithubStatus"]>
      profile={profile}
      sensitive
      resource="github"
      label="GitHub App"
      sample={() => ({
        app: {
          name: "Deployments",
          id: 12,
          owner: "example",
          organization: true,
          slug: "example",
          webhook: true,
          connected_at_ms: Date.now() - 604800000,
        },
        source: "changed",
        webhook_url: "https://git.example.com/hooks/github",
        last_delivery_ms: Date.now() - 60000,
      })}
      load={(client, signal) => readResult(settle(client.GET("/api/v1/github", { signal })))}
    >
      {(data) => (
        <App
          profile={profile}
          data={data}
          key={JSON.stringify([data.app?.id, data.app?.webhook, data.webhook_url])}
        />
      )}
    </Read>
  );
}

function App({ profile, data }: Connection & { data: Schemas["GithubStatus"] }) {
  const { editable, save, pending } = useIntegration(profile);
  const check = useChange(profile);
  const [report, setReport] = useState<Schemas["GithubCheck"]>();
  const { app, webhook_url: url, last_delivery_ms: last } = data;
  if (app === undefined || app === null)
    return (
      <>
        <Section title="GitHub App">
          <Row title="No connected app" />
        </Section>
        {editable && (
          <DashboardLinks
            profile={profile}
            links={{ "Connect GitHub App": "/dashboard/settings?tab=connections&github=connect" }}
          />
        )}
      </>
    );
  const pinned = data.source === "configured";
  const busy = pending || check.pending;
  const slug = encodeURIComponent(app.slug);
  const settings =
    (app.organization ? "/organizations/" + encodeURIComponent(app.owner) : "") +
    "/settings/apps/" +
    slug;
  async function visit(path: string) {
    if (profile.origin === undefined) {
      Alert.alert("Sample only", "No GitHub account is connected.");
      return;
    }
    try {
      await WebBrowser.openBrowserAsync("https://github.com" + path);
      setReport(undefined);
      await refresh(profile.id);
    } catch (error) {
      Alert.alert("Couldn’t open GitHub", String(error));
    }
  }
  function inspect() {
    if (check.sample) {
      setReport({
        installations: [
          { account: "example", suspended: false, all_repositories: false, push: true },
        ],
        webhook_url: url ?? null,
        latest_delivery: {
          event: "push",
          status: "OK",
          status_code: 200,
          delivered_at: new Date().toISOString(),
        },
      });
      return;
    }
    void check.send(
      (client, _, __, signal) => readResult(settle(client.GET("/api/v1/github/check", { signal }))),
      setReport,
    );
  }
  const attempt = report?.latest_delivery;
  return (
    <Section title="GitHub App">
      <Row
        title={app.name}
        icon="shippingbox"
        detail={"@" + app.owner}
        value={pinned ? "Configured" : "Connected"}
      />
      <Editor
        title="Push delivery"
        value={
          !app.webhook
            ? "Off"
            : typeof url !== "string"
              ? "Missing host"
              : typeof last === "number"
                ? "Receiving"
                : "Waiting"
        }
        detail={url ?? "Set a webhook hostname under Network."}
      >
        {typeof last === "number" && (
          <Row title="Last accepted" detail={new Date(last).toLocaleString()} />
        )}
        {editable && !pinned && (
          <>
            {typeof url === "string" && (
              <Button
                title={app.webhook ? "Update webhook" : "Enable push delivery"}
                disabled={busy}
                onPress={() => {
                  save(
                    "Update " + app.name + " on GitHub?",
                    "Point its webhook at " +
                      url +
                      " and replace the secret. Installations stay connected.",
                    "Update",
                    false,
                    (client, signal) =>
                      settle(client.PUT("/api/v1/github/app/webhook", { signal })),
                    ({ activate }) => {
                      setReport(undefined);
                      Alert.alert(
                        "Webhook updated",
                        activate
                          ? "In GitHub App settings, turn on Active and subscribe to Push."
                          : "Check the next delivery in GitHub App settings.",
                      );
                    },
                  );
                }}
              />
            )}
            {app.webhook && (
              <Button
                title="Disable push delivery"
                disabled={busy}
                destructive
                onPress={() => {
                  save(
                    "Disable pushes for " + app.name + "?",
                    "Applications depending on the webhook will stop following pushes. Repository reads continue.",
                    "Disable",
                    true,
                    (client, signal) =>
                      settle(client.DELETE("/api/v1/github/app/webhook", { signal })),
                    () => {
                      setReport(undefined);
                      Alert.alert("Delivery disabled", "Turn off the webhook on GitHub too.");
                    },
                  );
                }}
              />
            )}
          </>
        )}
        <Button
          title="GitHub App settings"
          onPress={() => {
            void visit(settings);
          }}
        />
      </Editor>
      <Button title="Check installations" disabled={busy} onPress={inspect} />
      {report !== undefined && (
        <>
          {report.installations.length === 0 && <Row title="No installations" />}
          {report.installations.map((item) => (
            <Row
              key={item.account}
              title={item.account}
              value={item.suspended ? "Suspended" : item.push ? "Push" : "Read"}
              detail={item.all_repositories ? "All repositories" : "Selected repositories"}
            />
          ))}
          <Row
            title="Delivery URL on GitHub"
            detail={report.webhook_url ?? "None"}
            tone={app.webhook && report.webhook_url !== url ? "warn" : "muted"}
          />
          {attempt !== undefined && attempt !== null && (
            <Row
              title={attempt.event + " · " + attempt.status}
              value={String(attempt.status_code)}
              detail={attempt.delivered_at}
            />
          )}
        </>
      )}
      {editable && (
        <Button
          title="Choose repositories"
          onPress={() => {
            void visit("/apps/" + slug + "/installations/new");
          }}
        />
      )}
      {editable && (!pinned || data.overrides_stored === true) && (
        <Button
          disabled={busy}
          title={pinned ? "Delete saved app" : "Disconnect GitHub App"}
          destructive
          onPress={() => {
            save(
              "Remove saved GitHub connection?",
              pinned
                ? "The configured app stays active."
                : "Private builds and push deployments using " +
                    app.name +
                    " may stop. The app stays on GitHub.",
              "Disconnect",
              true,
              (client, signal) => settle(client.DELETE("/api/v1/github/app", { signal })),
              (removed) => {
                Alert.alert("Disconnected " + removed.name);
              },
            );
          }}
        />
      )}
    </Section>
  );
}
