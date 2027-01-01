import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";

import { Read } from "./browse.tsx";
import { useChange } from "./change.ts";
import { permitted } from "./commands.ts";
import { readResult, useIntegration, type Connection } from "./integration.tsx";
import { refresh } from "./profileScreen.tsx";
import { since } from "./time.ts";
import { toast } from "./toast.tsx";
import { Input, Button, Row, Section } from "./ui.tsx";

/** The machine that builds images, when it isn’t the daemon’s own host. */
export function BuildMachine({ profile }: Connection) {
  return (
    <Read<Schemas["BuildMachine"]>
      profile={profile}
      resource="build-machine"
      label="build machine"
      sample={() => ({
        source: "changed",
        stored: true,
        status: {
          endpoint: "tls://build.example.ts.net:1234",
          repository: "registry.example.com/builds",
          last_check: { checked_at_ms: Date.now() - 240000, reachable: true },
        },
      })}
      load={(client, signal) =>
        readResult(settle(client.GET("/api/v1/system/build-machine", { signal })))
      }
    >
      {(data) => (
        <Machine
          profile={profile}
          data={data}
          key={JSON.stringify([
            data.source,
            data.stored,
            data.status?.endpoint,
            data.status?.repository,
          ])}
        />
      )}
    </Read>
  );
}

function Machine({
  profile,
  data: { source, stored, status },
}: Connection & { data: Schemas["BuildMachine"] }) {
  const check = useChange(profile);
  const operate = check.sample || permitted(profile, undefined, "system:operate");
  const pinned = source === "configured";
  const [endpoint, setEndpoint] = useState(status?.endpoint ?? "");
  const [image, setImage] = useState(status?.repository ?? "");
  const { pending, editable, save } = useIntegration(
    profile,
    endpoint !== (status?.endpoint ?? "") || image !== (status?.repository ?? ""),
  );
  const builder = endpoint.trim();
  const repository = image.trim();
  const last = status?.last_check;
  const busy = pending || check.pending;
  function inspect() {
    void check.send(
      async (client, current, _, signal) => {
        if (!permitted(current, undefined, "system:operate"))
          throw new Error("You need system:operate.");
        const result = await readResult(
          settle(client.POST("/api/v1/system/builder/check", { signal })),
        );
        await refresh(profile.id);
        return result.reachable;
      },
      (reachable) => {
        toast(
          reachable ? "The build machine answers" : "The build machine doesn’t answer",
          reachable ? "ok" : "bad",
        );
      },
      () => true,
    );
  }
  return (
    <>
      <Section
        {...(pinned
          ? { footer: "Set in the host configuration." }
          : status === undefined || status === null
            ? { footer: "Builds run on the daemon’s host until you connect a machine." }
            : {})}
      >
        {status === undefined || status === null ? (
          <Row title="The daemon’s host" icon="server.rack" value="In use" />
        ) : (
          <Row title={status.repository} icon="hammer" detail={`Built at ${status.endpoint}`} />
        )}
        {last === undefined || last === null ? null : (
          <Row
            title={`Checked ${since(last.checked_at_ms)}`}
            value={last.reachable ? "Reachable" : "Unavailable"}
            tone={last.reachable ? "ok" : "bad"}
            {...(typeof last.message === "string" ? { detail: last.message } : {})}
          />
        )}
        {operate && typeof status?.endpoint === "string" ? (
          <Button title="Check again" disabled={busy} onPress={inspect} />
        ) : null}
      </Section>
      {editable && !pinned && (
        <>
          <Section
            title={stored ? "Change machine" : "Connect a machine"}
            footer="A BuildKit daemon reached over TLS, and a registry both machines can use."
          >
            <Input
              label="BuildKit address"
              placeholder="tls://build.example.ts.net:1234"
              keyboardType="url"
              value={endpoint}
              onChangeText={setEndpoint}
            />
            <Input
              label="Registry repository"
              placeholder="registry.example.ts.net:5000/piqueld"
              value={image}
              onChangeText={setImage}
            />
          </Section>
          {builder === (status?.endpoint ?? "") &&
          repository === (status?.repository ?? "") ? null : (
            <Section>
              <Button
                primary
                title="Check and connect"
                disabled={busy || !builder.startsWith("tls://") || repository === ""}
                onPress={() => {
                  save(
                    "Connect build machine?",
                    `${builder}\n${repository}\nNew builds will send source to this machine after both checks pass. Running builds stay where they started.`,
                    "Connect",
                    false,
                    (client, signal) =>
                      settle(
                        client.PUT("/api/v1/system/build-machine", {
                          signal,
                          body: { builder, repository },
                        }),
                      ),
                    "Build machine connected",
                  );
                }}
              />
            </Section>
          )}
        </>
      )}
      {editable && stored && (
        <Section>
          <Button
            destructive
            disabled={busy}
            title="Disconnect saved machine"
            onPress={() => {
              save(
                "Disconnect saved machine?",
                pinned
                  ? "The configured machine stays in use."
                  : "New builds will run on the daemon host. Running builds finish on the remote machine.",
                "Disconnect",
                true,
                (client, signal) =>
                  settle(client.DELETE("/api/v1/system/build-machine", { signal })),
                "Build machine disconnected",
              );
            }}
          />
        </Section>
      )}
    </>
  );
}
