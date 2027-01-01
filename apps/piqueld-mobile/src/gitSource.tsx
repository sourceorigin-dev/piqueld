import { router, Stack } from "expo-router";
import { useState } from "react";
import { Keyboard } from "react-native";
import type { Schemas } from "@piqueld/client";

import { useChange } from "./change.ts";
import { permitted, type Target } from "./commands.ts";
import { Menu } from "./filters.tsx";
import { modify } from "./lifecycle.ts";
import type { Saved } from "./manifest.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { toast } from "./toast.tsx";
import { Input, Button, Section } from "./ui.tsx";

interface Props {
  profile: ViewProfile;
  application: Target["application"];
  saved: Saved;
}
type Connection = Schemas["RepositoryManifest"];
const modes = { off: "No", poll: "By checking", webhook: "On GitHub push" } as const;

function describe({ repository, path }: Connection) {
  return [
    repository.url,
    `${path} on ${repository.branch}`,
    typeof repository.commit === "string" ? `Pinned to ${repository.commit}` : null,
  ]
    .filter(Boolean)
    .join("\n");
}

/** The form for the repository an application’s manifest comes from. */
export function GitSource({ profile, application, saved }: Props) {
  const old = saved.repository;
  const repo = old?.repository;
  const initial = {
    url: repo?.url ?? "",
    path: old?.path ?? "infra/piqueld/app.toml",
    branch: repo?.branch ?? "main",
    commit: repo?.commit ?? "",
    mode: modes[old?.sync.mode ?? "off"],
    seconds: String(old?.sync.mode === "poll" ? old.sync.interval_seconds : 300),
  };
  const [draft, setDraft] = useState(initial);
  const { url, path, branch, commit, mode, seconds } = draft;
  const changed = JSON.stringify(draft) !== JSON.stringify(initial);
  const { pending, confirm, sample } = useChange(profile, changed);
  function field<Key extends keyof typeof initial>(key: Key) {
    return (value: (typeof initial)[Key]) => {
      setDraft((current) => ({ ...current, [key]: value }));
    };
  }
  const polling = mode === modes.poll;
  const invalidInterval =
    polling && (!/^\d+$/.test(seconds) || Number(seconds) < 60 || Number(seconds) > 86400);
  const wasSyncing = old !== undefined && old.sync.mode !== "off";
  const denied =
    !wasSyncing &&
    mode !== modes.off &&
    !sample &&
    !permitted(profile, application.id, "apps:deploy");
  const value: Connection = {
    repository: {
      url: url.trim(),
      branch: branch.trim(),
      commit: commit.trim() === "" ? null : commit.trim(),
    },
    path: path.trim(),
    sync: polling
      ? { mode: "poll", interval_seconds: Number(seconds) }
      : { mode: mode === modes.off ? "off" : "webhook" },
  };
  const inline = /^(?:https?:\/\/[^/]*@|[^/]+:\/\/[^/]*:[^/]*@)/i.test(value.repository.url);
  const unchanged =
    old !== undefined &&
    repo?.url === value.repository.url &&
    old.path === value.path &&
    old.sync.mode === value.sync.mode &&
    (old.sync.mode !== "poll" || old.sync.interval_seconds === Number(seconds));
  function review(next: Connection | null) {
    Keyboard.dismiss();
    confirm(
      (next === null ? "Disconnect Git from " : "Save repository for ") + application.name + "?",
      [
        next === null ? old?.repository.url : describe(next),
        next === null
          ? "Keep the saved configuration and stop loading from Git. Automatic deployments will stop."
          : next.sync.mode === "off"
            ? "Automatic deployments will be off. The next deployment loads the manifest from Git."
            : "Automatic deployments can begin immediately for previews and opted-in environments. Only use a repository you trust.",
      ].join("\n\n"),
      next === null ? "Disconnect" : "Save",
      next === null,
      (client, current, key, signal) =>
        modify(
          client,
          current,
          application,
          { kind: "repository", value: next, wasSyncing },
          key,
          signal,
        ),
      () => {
        router.back();
        toast(next === null ? "Repository disconnected" : "Repository saved");
      },
    );
  }
  const problem = inline
    ? "Remove the credentials from the URL. Set up access on the Server tab."
    : invalidInterval
      ? "Poll every 60 to 86,400 seconds."
      : denied
        ? "Turning on automatic deployment requires apps:deploy."
        : undefined;
  return (
    <>
      <Stack.Screen options={{ title: "Repository" }} />
      <Section
        footer={
          inline && problem !== undefined
            ? problem
            : "piqueld loads the manifest from this file on each deployment."
        }
      >
        <Input
          label="Repository URL"
          placeholder="https://github.com/example/app.git"
          keyboardType="url"
          value={url}
          onChangeText={field("url")}
        />
        {repo === undefined && (
          <Input label="Branch" value={branch} onChangeText={field("branch")} />
        )}
        {repo === undefined && (
          <Input
            label="Commit (optional)"
            placeholder="Newest on the branch"
            value={commit}
            onChangeText={field("commit")}
          />
        )}
        <Input label="Manifest file" value={path} onChangeText={field("path")} />
      </Section>
      <Section
        footer={
          (inline ? undefined : problem) ??
          (mode === modes.webhook
            ? "Needs a GitHub HTTPS URL, and a GitHub App with pushes turned on."
            : polling
              ? "piqueld looks for new commits this often."
              : "Deployments start only when someone asks.")
        }
      >
        <Menu
          label="Follow changes"
          choices={Object.values(modes)}
          value={mode}
          onChange={field("mode")}
        />
        {polling && (
          <Input
            label="Seconds between checks"
            keyboardType="number-pad"
            value={seconds}
            onChangeText={field("seconds")}
          />
        )}
      </Section>
      {unchanged ? null : (
        <Section>
          <Button
            primary
            title={old === undefined ? "Connect repository" : "Save repository"}
            disabled={
              pending ||
              problem !== undefined ||
              value.repository.url === "" ||
              value.repository.branch === "" ||
              value.path === ""
            }
            onPress={() => {
              review(value);
            }}
          />
        </Section>
      )}
      {old !== undefined && (
        <Section>
          <Button
            title="Disconnect repository"
            destructive
            disabled={pending}
            onPress={() => {
              review(null);
            }}
          />
        </Section>
      )}
    </>
  );
}
