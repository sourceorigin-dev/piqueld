import { settle, type Schemas } from "@piqueld/client";
import * as WebBrowser from "expo-web-browser";
import { useState } from "react";
import { Alert } from "react-native";

import { Read } from "./browse.tsx";
import { useChange } from "./change.ts";
import { readResult, useIntegration, type Connection } from "./integration.tsx";
import { refresh } from "./profileScreen.tsx";
import { since } from "./time.ts";
import { toast } from "./toast.tsx";
import { reportFailure, Button, Empty, Headline, Row, Section } from "./ui.tsx";

/** The GitHub App that reads private repositories and reports pushes. */
export function GitHub({ profile }: Connection) {
  return (
    <Read<Schemas["GithubStatus"]>
      profile={profile}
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
  async function visit(url: string) {
    if (profile.origin === undefined) {
      toast("The sample can’t open this", "muted");
      return;
    }
    try {
      await WebBrowser.openBrowserAsync(url, { dismissButtonStyle: "done" });
      setReport(undefined);
      await refresh(profile.id);
    } catch (error) {
      Alert.alert("Couldn’t open the page", String(error));
    }
  }
  if (app === undefined || app === null)
    return (
      <Empty
        icon="chevron.left.forwardslash.chevron.right"
        title="No GitHub App"
        detail={
          editable
            ? "Connect one to read private repositories and deploy on push. You create it on the dashboard, then manage it here."
            : "Connecting one requires settings:manage."
        }
      >
        {editable ? (
          <Section>
            <Button
              primary
              title="Connect on the dashboard"
              hint="Opens the dashboard in a browser sheet"
              onPress={() => {
                visit(`${profile.origin ?? ""}/dashboard/settings?tab=connections`).catch(
                  reportFailure,
                );
              }}
            />
          </Section>
        ) : null}
      </Empty>
    );
  const pinned = data.source === "configured";
  const busy = pending || check.pending;
  const slug = encodeURIComponent(app.slug);
  const settings =
    "https://github.com" +
    (app.organization ? "/organizations/" + encodeURIComponent(app.owner) : "") +
    "/settings/apps/" +
    slug;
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
    check.send(
      (client, _, __, signal) => readResult(settle(client.GET("/api/v1/github/check", { signal }))),
      setReport,
    );
  }
  const attempt = report?.latest_delivery;
  const push = !app.webhook
    ? { value: "Off" }
    : typeof url !== "string"
      ? { value: "No hostname", tone: "warn" as const }
      : typeof last === "number"
        ? { value: "Receiving", tone: "ok" as const }
        : { value: "Waiting", tone: "pending" as const };
  return (
    <>
      <Headline
        tone="ok"
        title={app.name}
        detail={`Connected to ${app.owner}${pinned ? " by the host configuration" : ""}`}
      />
      <Section>
        {editable && (
          <Row
            title="Choose repositories"
            icon="folder.badge.plus"
            hint="Opens GitHub"
            onPress={() => {
              visit(`https://github.com/apps/${slug}/installations/new`).catch(reportFailure);
            }}
          />
        )}
        <Row
          title="App settings on GitHub"
          icon="safari"
          hint="Opens GitHub"
          onPress={() => {
            visit(settings).catch(reportFailure);
          }}
        />
      </Section>
      <Section
        title="Pushes"
        footer={
          typeof url === "string"
            ? "GitHub reports pushes here, so branches deploy as they change."
            : "Set a hostname for pushes under Addresses to deploy branches as they change."
        }
      >
        <Row
          title={typeof last === "number" ? `Last push ${since(last)}` : "No pushes yet"}
          icon="arrow.down.circle"
          {...push}
          {...(typeof url === "string" ? { detail: url } : {})}
        />
        {editable && !pinned && typeof url === "string" && (
          <Button
            title={app.webhook ? "Replace webhook" : "Turn on pushes"}
            disabled={busy}
            onPress={() => {
              save(
                `Update ${app.name} on GitHub?`,
                `Point its webhook at ${url} and replace the secret. Installations stay connected.`,
                "Update",
                false,
                (client, signal) => settle(client.PUT("/api/v1/github/app/webhook", { signal })),
                ({ activate }) => {
                  setReport(undefined);
                  if (activate)
                    Alert.alert(
                      "One step left on GitHub",
                      "In the app’s settings, turn on Active and subscribe to Push.",
                    );
                  else toast("Webhook updated");
                },
              );
            }}
          />
        )}
        {editable && !pinned && app.webhook && (
          <Button
            title="Turn off pushes"
            disabled={busy}
            destructive
            onPress={() => {
              save(
                `Turn off pushes for ${app.name}?`,
                "Applications depending on the webhook will stop following pushes. Repository reads continue.",
                "Turn off",
                true,
                (client, signal) => settle(client.DELETE("/api/v1/github/app/webhook", { signal })),
                () => {
                  setReport(undefined);
                  Alert.alert("Pushes are off", "Turn off the webhook on GitHub too.");
                },
              );
            }}
          />
        )}
      </Section>
      {report === undefined ? (
        <Section footer="Asks GitHub where the app is installed and how the last delivery went.">
          <Button title="Check with GitHub" disabled={busy} onPress={inspect} />
        </Section>
      ) : (
        <Section title="On GitHub">
          {report.installations.length === 0 && (
            <Row title="Not installed" detail="Choose repositories to install the app." />
          )}
          {report.installations.map((item) => (
            <Row
              key={item.account}
              title={item.account}
              {...(item.suspended
                ? { value: "Suspended", tone: "warn" as const }
                : { value: item.push ? "Reads and pushes" : "Reads" })}
              detail={item.all_repositories ? "All repositories" : "Selected repositories"}
            />
          ))}
          <Row
            title="Webhook"
            detail={report.webhook_url ?? "None"}
            {...(app.webhook && report.webhook_url !== url
              ? { value: "Different address", tone: "warn" as const }
              : {})}
          />
          {attempt !== undefined && attempt !== null && (
            <Row
              title={`Last delivery, ${attempt.event}`}
              value={String(attempt.status_code)}
              tone={attempt.status_code < 300 ? "ok" : "bad"}
              detail={`${attempt.status}, ${since(Date.parse(attempt.delivered_at))}`}
            />
          )}
        </Section>
      )}
      {editable && (!pinned || data.overrides_stored === true) && (
        <Section>
          <Button
            disabled={busy}
            title={pinned ? "Delete saved app" : "Disconnect"}
            destructive
            onPress={() => {
              save(
                pinned ? "Delete saved app?" : `Disconnect ${app.name}?`,
                pinned
                  ? "The configured app stays active."
                  : "Private builds and push deployments may stop. The app stays on GitHub.",
                pinned ? "Delete" : "Disconnect",
                true,
                (client, signal) => settle(client.DELETE("/api/v1/github/app", { signal })),
                (removed) => {
                  toast(`Disconnected ${removed.name}`);
                },
              );
            }}
          />
        </Section>
      )}
    </>
  );
}
