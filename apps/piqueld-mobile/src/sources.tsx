import { settle, type Schemas } from "@piqueld/client";
import { Alert } from "react-native";

import { Read } from "./browse.tsx";
import { useChange } from "./change.ts";
import { permitted } from "./commands.ts";
import type { ViewProfile } from "./profileScreen.tsx";
import { failure } from "./session.ts";
import { Button, Row, Section } from "./ui.tsx";

export function Sources({ profile }: { profile: ViewProfile }) {
  const { confirm, sample, pending } = useChange(profile);
  const operate = sample || permitted(profile, undefined, "system:operate");
  function checkBuilder() {
    confirm(
      "Check the build machine?",
      "Check the builder and registry used for new builds.",
      "Check",
      false,
      async (client, current, _, signal) => {
        if (!permitted(current, undefined, "system:operate"))
          throw new Error("You need system:operate.");
        const result = await settle(client.POST("/api/v1/system/builder/check", { signal }));
        if (!result.ok) throw failure(result.failure);
        return result.data.data;
      },
      (check) => {
        Alert.alert(
          check.reachable ? "Build machine reachable" : "Build machine unavailable",
          check.message ?? new Date(check.checked_at_ms).toLocaleString(),
        );
      },
    );
  }
  function checkGithub() {
    confirm(
      "Check GitHub App?",
      "Ask GitHub which accounts have installed the connected app and check its latest delivery.",
      "Check",
      false,
      async (client, _, __, signal) => {
        const result = await settle(client.GET("/api/v1/github/check", { signal }));
        if (!result.ok) throw failure(result.failure);
        return result.data.data;
      },
      ({ installations, latest_delivery }) => {
        const rows = installations.map((item) =>
          [
            item.account,
            item.suspended
              ? "Suspended"
              : item.all_repositories
                ? "All repositories"
                : "Selected repositories",
            item.push ? "Push enabled" : null,
          ]
            .filter(Boolean)
            .join(" • "),
        );
        if (rows.length === 0) rows.push("No installations.");
        if (latest_delivery !== undefined && latest_delivery !== null)
          rows.push(
            [
              latest_delivery.event,
              latest_delivery.status,
              String(latest_delivery.status_code),
              latest_delivery.delivered_at,
            ].join(" • "),
          );
        Alert.alert("GitHub installations", rows.join("\n"));
      },
    );
  }
  return (
    <>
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
          last_delivery_ms: Date.now() - 60000,
        })}
        load={async (client, signal) => {
          const result = await settle(client.GET("/api/v1/github", { signal }));
          if (!result.ok) throw failure(result.failure);
          return result.data.data;
        }}
      >
        {({ app, last_delivery_ms }) => (
          <Section title="GitHub App">
            {app === undefined || app === null ? (
              <Row title="No connected app" />
            ) : (
              <>
                <Row
                  title={app.name}
                  detail={app.owner}
                  icon="shippingbox"
                  value={app.webhook ? "Push enabled" : "Polling"}
                />
                {typeof last_delivery_ms === "number" ? (
                  <Row title="Last delivery" detail={new Date(last_delivery_ms).toLocaleString()} />
                ) : null}
                <Button title="Check installations" disabled={pending} onPress={checkGithub} />
              </>
            )}
          </Section>
        )}
      </Read>
      <Read<Schemas["SshRepositoryView"][]>
        profile={profile}
        sensitive
        resource="ssh-repositories"
        label="SSH repositories"
        sample={() => [
          {
            repository: "git.example.com/team/storefront",
            public_key: "",
            source: "configured",
            trust_configured: true,
            host_keys: [],
          },
        ]}
        load={async (client, signal) => {
          const result = await settle(client.GET("/api/v1/system/ssh-repositories", { signal }));
          if (!result.ok) throw failure(result.failure);
          return result.data.data;
        }}
      >
        {(items) => (
          <Section title="SSH repositories">
            {items.length === 0 ? (
              <Row title="No saved repositories" />
            ) : (
              items.map((item) => (
                <Row
                  key={item.repository}
                  title={item.repository}
                  detail={item.trust_configured ? "Host trust configured" : "Host trust missing"}
                  tone={item.trust_configured ? "muted" : "warn"}
                  value={item.source}
                />
              ))
            )}
          </Section>
        )}
      </Read>
      <Read<Schemas["BuildMachine"]>
        profile={profile}
        sensitive
        resource="build-machine"
        label="build machine"
        sample={() => ({
          source: "configured",
          stored: false,
          status: {
            endpoint: "builder.example.com",
            repository: "registry.example.com/builds",
            last_check: { checked_at_ms: Date.now() - 240000, reachable: true },
          },
        })}
        load={async (client, signal) => {
          const result = await settle(client.GET("/api/v1/system/build-machine", { signal }));
          if (!result.ok) throw failure(result.failure);
          return result.data.data;
        }}
      >
        {({ status }) => {
          const check = status?.last_check;
          return (
            <Section title="Build machine">
              {status === undefined || status === null ? (
                <Row title="Build on daemon host" />
              ) : (
                <>
                  <Row title={status.endpoint} icon="hammer" detail={status.repository} />
                  {check === undefined || check === null ? (
                    <Row title="No check recorded" />
                  ) : (
                    <Row
                      title={check.reachable ? "Reachable" : "Unavailable"}
                      tone={check.reachable ? "ok" : "bad"}
                      detail={[check.message, new Date(check.checked_at_ms).toLocaleString()]
                        .filter(Boolean)
                        .join("\n")}
                    />
                  )}
                  {operate ? (
                    <Button title="Check build machine" disabled={pending} onPress={checkBuilder} />
                  ) : null}
                </>
              )}
            </Section>
          );
        }}
      </Read>
    </>
  );
}
