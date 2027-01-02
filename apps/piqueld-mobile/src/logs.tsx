import { settle, type Schemas } from "@piqueld/client";
import { useQuery } from "@tanstack/react-query";
import { Stack, useLocalSearchParams } from "expo-router";
import { useEffect, useRef, useState } from "react";
import { Share, StyleSheet, Text, View } from "react-native";

import { SampleRecovery } from "./controls.tsx";
import { Shown, useRead } from "./browse.tsx";
import type { EnvironmentProps } from "./environment.tsx";
import { LogHistory, type Filter, type OutputLine as Line } from "./follow.ts";
import { HeaderItems } from "./header.tsx";
import { profiles, useProfileVisible, type ViewProfile } from "./profileScreen.tsx";
import { useRuntime } from "./runtime.tsx";
import { sampleLogs } from "./sample.ts";
import { envelope, failure, PermissionDenied, SessionExpired } from "./session.ts";
import { brand } from "./theme.ts";
import { day } from "./time.ts";
import { Transcript } from "./transcript.tsx";
import { reportFailure, Empty, Glyph, Screen } from "./ui.tsx";

const streams = ["All output", "stdout", "stderr"] as const;
const windows = {
  "Last 15 minutes": 900,
  "Last hour": 3600,
  "Last 6 hours": 21_600,
  "Last 24 hours": 86_400,
} as const;
type Window = (typeof windows)[keyof typeof windows];

/** How many lines to read at first, which is the most the daemon returns. */
const TAIL = 1000;

interface Choice {
  service: string | undefined;
  stream: (typeof streams)[number];
  window: Window;
}

/** An environment’s output, newest at the bottom, following it live until paused. */
export function Logs(props: EnvironmentProps) {
  const { profile, environment } = props;
  const { service } = useLocalSearchParams<{ service?: string }>();
  const [choice, setChoice] = useState<Choice>({
    service,
    stream: "All output",
    window: windows["Last 24 hours"],
  });
  const [paused, setPaused] = useState(false);
  const [search, setSearch] = useState("");
  const shown = useRef<readonly Line[]>([]);
  const services = useRuntime({ profile, environment }).data?.observed.services ?? [];
  const filter: Filter = {
    ...(choice.service === undefined ? {} : { service: choice.service }),
    ...(choice.stream === "All output" ? {} : { stream: choice.stream }),
  };
  const resource = `logs/${environment.id}/${JSON.stringify(choice)}`;
  const reply = useRead<Schemas["LogRecord"][]>({
    staleTime: Infinity,
    gcTime: 0,
    profile,
    resource,
    sample: () => sampleLogs(environment, choice.stream, choice.service).items,
    load: async (client, signal) => {
      const result = await settle(
        client.GET("/api/v1/environments/{id}/logs", {
          params: {
            path: { id: environment.id },
            query: { tail: TAIL, since_seconds: choice.window, ...filter },
          },
          signal,
        }),
      );
      if (!result.ok) throw failure(result.failure);
      const items = envelope(result.data)?.items;
      if (
        !Array.isArray(items) ||
        items.some((item) => choice.service !== undefined && item.service !== choice.service)
      )
        throw new Error("The dashboard returned invalid log output.");
      return items;
    },
  });
  const pick = (next: Partial<Choice>) => () => {
    setChoice({ ...choice, ...next });
  };
  return (
    <>
      <Stack.Screen options={{ title: choice.service ?? "Logs" }} />
      <Stack.SearchBar
        placeholder="Find in output"
        placement="integratedButton"
        autoCapitalize="none"
        onChangeText={({ nativeEvent }) => {
          setSearch(nativeEvent.text);
        }}
      />
      <HeaderItems
        items={[
          {
            title: paused ? "Follow live" : "Pause",
            icon: paused ? "play" : "pause",
            run: () => {
              setPaused(!paused);
            },
          },
          {
            title: "Output options",
            icon: "line.3.horizontal.decrease",
            items: [
              {
                title: "Service",
                icon: "square.stack.3d.up",
                group: [
                  {
                    title: "All services",
                    on: choice.service === undefined,
                    run: pick({ service: undefined }),
                  },
                  ...services.map(({ name }) => ({
                    title: name,
                    on: choice.service === name,
                    run: pick({ service: name }),
                  })),
                ],
              },
              {
                title: "Stream",
                icon: "text.alignleft",
                group: streams.map((stream) => ({
                  title: stream,
                  on: choice.stream === stream,
                  run: pick({ stream }),
                })),
              },
              {
                title: "Period",
                icon: "clock",
                group: Object.entries(windows).map(([title, window]) => ({
                  title,
                  on: choice.window === window,
                  run: pick({ window }),
                })),
              },
              profile.origin === undefined
                ? null
                : {
                    title: "Share output",
                    icon: "square.and.arrow.up",
                    run: () => {
                      if (shown.current.length === 0) return;
                      const message = shown.current
                        .map((line) => `${line.timestamp} ${line.service} ${line.message}`)
                        .join("\n");
                      Share.share({ message }).catch(reportFailure);
                    },
                  },
            ],
          },
        ]}
      />
      {reply.data === undefined || reply.error instanceof PermissionDenied ? (
        <Screen>
          <Shown reply={reply} label="output">
            {() => null}
          </Shown>
        </Screen>
      ) : (
        <Feed
          key={
            profile.origin === undefined
              ? `${resource}/${environment.status?.state ?? ""}`
              : resource
          }
          header={profile.origin === undefined ? <SampleRecovery {...props} /> : null}
          profile={profile}
          environment={environment.id}
          initial={reply.data}
          filter={filter}
          resource={resource}
          paused={paused}
          search={search}
          onShow={(lines) => {
            shown.current = lines;
          }}
        />
      )}
    </>
  );
}

/** Follow an environment’s output from the last line of `initial`, reconnecting after a dropped stream. */
function useFollow({
  profile,
  environment,
  initial,
  filter,
  resource,
  paused,
}: {
  profile: ViewProfile;
  environment: string;
  initial: Schemas["LogRecord"][];
  filter: Filter;
  resource: string;
  paused: boolean;
}) {
  const visible = useProfileVisible();
  const [history] = useState(() => new LogHistory(initial));
  const [lines, setLines] = useState(history.lines);
  const active = visible && !paused && profile.origin !== undefined;
  const { failureReason, error } = useQuery(
    {
      queryKey: [profile.id, "idle"],
      queryFn: () => null,
      ...(profile.origin === undefined
        ? {}
        : profiles.read(profile, `follow/${resource}`, async (client, signal) => {
            await history.follow(client, signal, environment, filter, setLines);
            return null;
          })),
      subscribed: active,
      enabled: active,
      gcTime: 0,
      staleTime: 0,
      retry: (_, reason) =>
        !(reason instanceof PermissionDenied || reason instanceof SessionExpired),
      retryDelay: (attempt) => Math.min(1000 * 2 ** attempt, 15_000),
    },
    profiles.queries,
  );
  return { lines, active, problem: error ?? failureReason };
}

function time(timestamp: string) {
  const date = new Date(timestamp);
  return Number.isNaN(date.getTime()) ? timestamp : date.toLocaleTimeString([], { hour12: false });
}

function Feed({
  search,
  onShow,
  header,
  ...source
}: Parameters<typeof useFollow>[0] & {
  search: string;
  header: React.ReactNode;
  onShow: (lines: readonly Line[]) => void;
}) {
  const { lines, active, problem } = useFollow(source);
  const term = search.trim().toLowerCase();
  const matching =
    term === ""
      ? lines
      : lines.filter(({ message, service }) =>
          `${service} ${message}`.toLowerCase().includes(term),
        );
  useEffect(() => {
    onShow(matching);
    return () => {
      onShow([]);
    };
  });
  if (problem instanceof PermissionDenied)
    return (
      <Screen>
        <Empty
          icon="lock"
          title="Access to this output ended"
          detail="Ask an administrator for access to service logs."
        />
      </Screen>
    );
  const single = source.filter.service !== undefined;
  return (
    <Transcript
      header={header}
      lines={matching.map(({ order, message, timestamp, stream, service, task_id }, i) => {
        const before = matching[i - 1];
        const same = before?.service === service && before.task_id === task_id;
        const at = time(timestamp);
        const today = day(Date.parse(timestamp));
        const changed = before !== undefined && day(Date.parse(before.timestamp)) !== today;
        const headed = (!single && !same) || changed;
        return {
          key: String(order),
          text: message,
          time: !headed && before !== undefined && time(before.timestamp) === at ? "" : at,
          stderr: stream === "stderr",
          day: changed ? today : undefined,
          from: single || !headed ? undefined : service,
          copy: single || !headed ? undefined : task_id.slice(0, 8),
        };
      })}
      empty={
        <Empty
          icon="text.alignleft"
          title={lines.length === 0 ? "No output yet" : "No matching lines"}
          detail={
            lines.length === 0
              ? "New lines appear here as the services write them."
              : `None of the ${lines.length.toLocaleString()} lines contain “${search.trim()}”.`
          }
        />
      }
      notice={
        problem === null ? null : (
          <View style={styles.notice}>
            <Glyph tone="warn" color={brand.tone.warn} />
            <Text style={styles.noticeText}>
              {active ? `${problem.message} Reconnecting.` : problem.message}
            </Text>
          </View>
        )
      }
    />
  );
}

const styles = StyleSheet.create({
  notice: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    paddingHorizontal: 16,
    paddingVertical: 11,
    borderRadius: 20,
    borderCurve: "continuous",
    backgroundColor: brand.ground,
  },
  noticeText: { color: brand.ink, fontSize: 14, flexShrink: 1 },
});
