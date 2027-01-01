import { useState } from "react";
import { Alert, Keyboard } from "react-native";
import type { Schemas } from "@piqueld/client";

import { useChange } from "./change.ts";
import { permitted, type Target } from "./commands.ts";
import { Menu } from "./filters.tsx";
import { Editor, Input } from "./integration.tsx";
import { modify } from "./lifecycle.ts";
import type { Saved } from "./manifest.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { Button, Row } from "./ui.tsx";

interface Props {
  profile: ViewProfile;
  application: Target["application"];
  saved: Saved;
}
type Connection = Schemas["RepositoryManifest"];
const modes = { off: "Off", poll: "Poll", webhook: "GitHub App webhook" } as const;

function describe({ repository, path, sync }: Connection, review = false) {
  return [
    repository.url,
    review && repository.branch + " • " + path,
    review && repository.commit,
    sync.mode === "poll"
      ? "Poll every " + String(sync.interval_seconds) + "s"
      : sync.mode === "off"
        ? "Automatic deployments off"
        : modes.webhook,
  ]
    .filter(Boolean)
    .join("\n");
}

export function GitSource(props: Props) {
  const { profile, application, saved } = props;
  const connection = saved.repository;
  const write =
    !application.delete_intent &&
    application.generation === saved.generation &&
    (profile.origin === undefined || permitted(profile, application.id, "apps:write"));
  if (!write && connection === undefined) return null;
  return (
    <Editor
      title={connection === undefined ? "Connect repository" : "Manifest repository"}
      detail={
        connection === undefined
          ? "Load a manifest from Git on deploy."
          : [describe(connection), saved.checked].filter(Boolean).join("\n")
      }
    >
      {write && <Draft {...props} />}
    </Editor>
  );
}

function Draft({ profile, application, saved }: Props) {
  const { pending, confirm, sample } = useChange(profile);
  const old = saved.repository;
  const repo = old?.repository;
  const [url, setURL] = useState(repo?.url ?? "");
  const [path, setPath] = useState(old?.path ?? "infra/piqueld/app.toml");
  const [branch, setBranch] = useState(repo?.branch ?? "main");
  const [commit, setCommit] = useState(repo?.commit ?? "");
  const [mode, select] = useState<(typeof modes)[keyof typeof modes]>(
    modes[old?.sync.mode ?? "off"],
  );
  const [seconds, setSeconds] = useState(
    String(old?.sync.mode === "poll" ? old.sync.interval_seconds : 300),
  );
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
        "Revision " + String(saved.generation),
        next === null ? old?.repository.url : describe(next, true),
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
        Alert.alert(next === null ? "Repository disconnected" : "Repository saved");
      },
    );
  }
  return (
    <>
      <Input
        label="Repository URL"
        placeholder="https://github.com/example/app.git"
        value={url}
        onChangeText={setURL}
      />
      {inline && (
        <Row title="Remove credentials from the URL" detail="Set up access on the Server tab." />
      )}
      {repo === undefined && (
        <>
          <Input label="Branch" value={branch} onChangeText={setBranch} />
          <Input
            label="Commit (optional)"
            placeholder="Full commit hash"
            value={commit}
            onChangeText={setCommit}
          />
        </>
      )}
      <Input label="Manifest path" value={path} onChangeText={setPath} />
      <Menu label="Deploy on push" choices={Object.values(modes)} value={mode} onChange={select} />
      {polling && (
        <Input
          label="Poll interval (seconds)"
          keyboardType="number-pad"
          value={seconds}
          onChangeText={setSeconds}
        />
      )}
      {invalidInterval && <Row title="Enter 60 to 86,400 whole seconds" />}
      {mode === modes.webhook && (
        <Row
          title="GitHub App"
          detail="Use a GitHub HTTPS URL and turn on pushes for the GitHub App on the Server tab."
        />
      )}
      {denied && <Row title="Turning on automatic deployment requires apps:deploy." />}
      <Button
        title="Review changes"
        disabled={
          pending ||
          denied ||
          unchanged ||
          inline ||
          invalidInterval ||
          value.repository.url === "" ||
          value.repository.branch === "" ||
          value.path === ""
        }
        onPress={() => {
          review(value);
        }}
      />
      {old !== undefined && (
        <Button
          title="Disconnect repository"
          destructive
          disabled={pending}
          onPress={() => {
            review(null);
          }}
        />
      )}
    </>
  );
}
