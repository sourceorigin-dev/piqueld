import { settle, type Schemas } from "@piqueld/client";
import { router, Stack } from "expo-router";

import { outcome } from "./deploymentStatus.ts";
import { subject } from "./eventHistory.ts";
import type { Scope } from "./events.tsx";
import { List, usePages } from "./list.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { sampleBuilds, sampleOutput } from "./sample.ts";
import { envelope, failure } from "./session.ts";
import { Transcript, type Printed } from "./transcript.tsx";
import { day } from "./time.ts";
import { Empty, Entry, Loading, Screen, Failed } from "./ui.tsx";

type Build = Schemas["BuildRecord"];

function title({ job, service }: Build) {
  return typeof job === "string" ? `Job ${job}` : `Build of ${service}`;
}

/** Every image build and job run, newest first. */
export function Builds({ profile, environment }: Pick<Scope, "profile" | "environment">) {
  const pages = usePages<Build>({
    profile,
    resource: `builds/${environment?.id ?? ""}`,
    interval: 10_000,
    sample: () =>
      sampleBuilds.filter(
        (item) => environment === undefined || item.environment_id === environment.id,
      ),
    load: async (client, signal, cursor) => {
      const result = await settle(
        client.GET("/api/v1/builds", {
          signal,
          params: {
            query: {
              limit: 30,
              ...(cursor === undefined ? {} : { cursor }),
              ...(environment === undefined ? {} : { environment_id: environment.id }),
            },
          },
        }),
      );
      if (!result.ok) throw failure(result.failure);
      const data = envelope(result.data);
      if (
        !Array.isArray(data?.items) ||
        data.items.some(
          (item) => environment !== undefined && item.environment_id !== environment.id,
        )
      )
        throw new Error("The dashboard returned unexpected builds.");
      return { items: data.items, next: data.next_cursor };
    },
  });
  return (
    <List
      pages={pages}
      label="builds and jobs"
      rowKey={({ id }) => String(id)}
      group={({ started_at_ms }) => day(started_at_ms)}
      empty={
        <Empty
          icon="hammer"
          title="No builds or jobs yet"
          detail="Images built from Git and jobs run before a rollout appear here with their output."
        />
      }
      row={(item) => {
        const status = outcome(item.state);
        const detail = [
          subject(profile, undefined, item.environment_id),
          item.commit?.slice(0, 8),
          typeof item.exit_code === "number" ? `exit ${String(item.exit_code)}` : null,
          item.log_expired ? "output expired" : null,
        ]
          .filter(Boolean)
          .join(", ");
        return (
          <Entry
            subject={title(item)}
            title={status.label}
            time={item.started_at_ms}
            tone={status.tone}
            detail={detail}
            {...(item.log_expired
              ? {}
              : {
                  hint: "Shows the output",
                  onPress: () => {
                    router.push({
                      pathname: "/profiles/[profile]/build",
                      params: {
                        profile: profile.id,
                        id: String(item.id),
                        title: title(item),
                        ...(status.tone === "pending" ? { running: "1" } : {}),
                      },
                    });
                  },
                })}
          />
        );
      }}
    />
  );
}

/** Split chunks of output, oldest first, into lines. */
function split(chunks: Schemas["BuildLogPage"]["items"]): Printed[] {
  const lines: Printed[] = [];
  let open = false;
  for (const { offset, stream, text } of chunks) {
    const parts = text.replaceAll("\r\n", "\n").split("\n");
    parts.forEach((part, i) => {
      const last = lines.at(-1);
      if (i === 0 && open && last !== undefined) last.text += part;
      else if (i < parts.length - 1 || part !== "")
        lines.push({
          key: `${String(offset)}.${String(i)}`,
          text: part,
          stderr: stream === "stderr",
        });
    });
    open = parts.at(-1) !== "";
  }
  return lines;
}

/** What one build or job printed, read again every few seconds while it runs. */
export function BuildOutput({
  profile,
  id,
  title,
  running,
}: {
  profile: ViewProfile;
  id: number;
  title: string;
  running: boolean;
}) {
  const pages = usePages<Schemas["BuildLogPage"], number>({
    profile,
    resource: `build-output/${String(id)}`,
    ...(running ? { interval: 3000 } : {}),
    sample: () => [sampleOutput(id)],
    load: async (client, signal, before) => {
      const result = await settle(
        client.GET("/api/v1/builds/{id}/logs", {
          params: { path: { id }, query: before === undefined ? {} : { before } },
          signal,
        }),
      );
      if (!result.ok) throw failure(result.failure);
      const data = envelope(result.data);
      if (!Array.isArray(data?.items))
        throw new Error("The dashboard returned invalid build output.");
      return { items: [data], next: data.previous_offset };
    },
  });
  const { items, error } = pages;
  const expired = items?.some((page) => page.expired) === true;
  return (
    <>
      <Stack.Screen options={{ title }} />
      {items === undefined ? (
        <Screen>
          {error === null ? (
            <Loading label="output" />
          ) : (
            <Failed
              title="Couldn’t read output"
              message={error.message}
              reading={pages.reading}
              retry={pages.retry}
            />
          )}
        </Screen>
      ) : (
        <Transcript
          lines={split(items.toReversed().flatMap((page) => page.items))}
          empty={
            <Empty
              icon="text.alignleft"
              title={expired ? "Output expired" : running ? "No output yet" : "No output"}
            />
          }
          {...(pages.more ? { onOldest: pages.next } : {})}
        />
      )}
    </>
  );
}
