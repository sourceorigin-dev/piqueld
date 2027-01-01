import { router } from "expo-router";
import { useState } from "react";
import { Alert, Keyboard } from "react-native";

import { Unavailable, useSelection } from "../../../browse.tsx";
import { useChange } from "../../../change.ts";
import { permitted, type Target } from "../../../commands.ts";
import { Menu } from "../../../filters.tsx";
import { modify, type Edit } from "../../../lifecycle.ts";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { Button, Field, Row, Section } from "../../../ui.tsx";

export default function Manage() {
  return <ProfileScreen content={Content} />;
}
function Content({ profile }: { profile: ViewProfile }) {
  const { application } = useSelection(profile);
  const { confirm, pending, sample } = useChange(profile);
  const [selected, select] = useState<string>();
  if (application === undefined || application.delete_intent) return <Unavailable />;
  const app = application;
  const write = sample || permitted(profile, app.id, "apps:write");
  const remove = sample || permitted(profile, app.id, "apps:delete");
  const telemetry = sample || permitted(profile, undefined, "telemetry:grant");
  const list = app.environments.filter((item) => item.kind?.type !== "preview");
  const current = list.find((item) => item.id === selected);
  function change(edit: Edit, title: string, message: string) {
    Keyboard.dismiss();
    const target = "env" in edit ? `${app.name} / ${edit.env.name}` : app.name;
    const deleting = edit.kind === "delete" || edit.kind === "remove";
    confirm(
      `${title}?`,
      `${target} • Revision ${String(app.generation)}\n${message}`,
      deleting ? "Delete" : edit.kind === "rename" ? "Delete and recreate" : "Save",
      deleting || edit.kind === "telemetry" || edit.kind === "rename",
      (client, fresh, key, signal) => modify(client, fresh, app, edit, key, signal),
      () => {
        select(undefined);
        if (edit.kind === "remove")
          router.dismissTo({
            pathname: "/profiles/[profile]/applications",
            params: { profile: profile.id },
          });
        Alert.alert(deleting ? "Deletion accepted" : "Settings saved", target);
      },
    );
  }
  function rename(env?: Target["environment"]) {
    const before = env?.name ?? app.name;
    Alert.prompt(
      "Rename",
      before,
      [
        { text: "Cancel", style: "cancel" },
        {
          text: "Review",
          onPress: (value) => {
            const name = value?.trim() ?? "";
            if (name !== "" && name !== before)
              change(
                env === undefined ? { kind: "name", value: name } : { kind: "rename", env, name },
                env === undefined ? "Rename application" : "Delete and recreate environment",
                env !== undefined
                  ? `${before} → ${name}\nThis deletes services, all secrets and deployment history, detaches volumes and creates an undeployed environment with a new ID. This can’t be undone.`
                  : `${before} → ${name}\nCheck references to the old name before deploying.`,
              );
          },
        },
      ],
      "plain-text",
      before,
    );
  }
  return (
    <>
      <Section title={app.name}>
        <Row title="Saved revision" value={String(app.generation)} />
        {write ? (
          <Button
            title="Rename application"
            disabled={pending}
            onPress={() => {
              rename();
            }}
          />
        ) : null}
      </Section>
      <Section title="Environments">
        {write ? (
          <Row
            title="Add environment"
            icon="plus.circle"
            expanded={selected === "new"}
            onPress={() => {
              select(selected === "new" ? undefined : "new");
            }}
          />
        ) : null}
        {list.map((env) => (
          <Row
            key={env.id}
            title={env.name}
            expanded={selected === env.id}
            detail={
              env.source.type === "promoted"
                ? `Promote from ${list.find((row) => env.source.type === "promoted" && row.id === env.source.environment)?.name ?? env.source.environment}`
                : env.source.type === "branch"
                  ? [env.source.branch, env.source.commit].filter(Boolean).join(" • ")
                  : "Saved manifest"
            }
            onPress={() => {
              select(selected === env.id ? undefined : env.id);
            }}
          />
        ))}
      </Section>
      {write && (selected === "new" || (current !== undefined && !current.delete_intent)) ? (
        <Source key={selected} env={current} list={list} change={change} pending={pending} />
      ) : null}
      {current !== undefined && !current.delete_intent ? (
        <Section title={current.name}>
          {write && remove ? (
            <Button
              title="Rename environment"
              disabled={pending}
              onPress={() => {
                rename(current);
              }}
            />
          ) : null}
          {write && current.source.type === "branch" && (current.source.commit ?? "") === "" ? (
            <Button
              disabled={pending}
              title={current.sync === true ? "Disable sync" : "Enable sync"}
              onPress={() => {
                change(
                  { kind: "sync", env: current, enabled: current.sync !== true },
                  "Change sync",
                  current.sync === true
                    ? "Stop automatic deployments."
                    : "Pushes can deploy this branch when repository sync is enabled.",
                );
              }}
            />
          ) : null}
          {telemetry ? (
            <Button
              disabled={pending}
              title={current.telemetry === true ? "Revoke telemetry" : "Grant telemetry"}
              onPress={() => {
                change(
                  { kind: "telemetry", env: current, enabled: current.telemetry !== true },
                  "Change telemetry access",
                  current.telemetry === true
                    ? "Stop forwarding installation telemetry. The receiving service will restart."
                    : "The receiving service may receive telemetry from every application and will restart.",
                );
              }}
            />
          ) : null}
          {remove ? (
            <Button
              title="Delete environment"
              destructive
              disabled={pending}
              onPress={() => {
                change(
                  { kind: "delete", env: current },
                  "Delete environment",
                  "Remove services, secrets and deployment history. Volumes detach and retain their data.",
                );
              }}
            />
          ) : null}
        </Section>
      ) : null}
      {remove && selected === undefined ? (
        <Section>
          <Button
            title="Delete application"
            destructive
            disabled={pending}
            onPress={() => {
              change(
                { kind: "remove" },
                "Delete application",
                `Remove all environments (${list.map((row) => row.name).join(", ")}), secrets, deployments and previews. Environment volumes detach. Preview volumes are permanently deleted.`,
              );
            }}
          />
        </Section>
      ) : null}
    </>
  );
}
type Environment = Target["environment"];
const choices = ["Default", "Branch", "Promote"] as const;
function Source({
  list,
  env,
  change,
  pending,
}: {
  list: Environment[];
  env: Environment | undefined;
  change: (edit: Edit, title: string, message: string) => void;
  pending: boolean;
}) {
  const targets = list.filter((row) => row.id !== env?.id && !row.delete_intent);
  const source = env?.source;
  const [name, setName] = useState("");
  const [mode, setMode] = useState<(typeof choices)[number]>(
    source?.type === "branch" ? "Branch" : source?.type === "promoted" ? "Promote" : "Default",
  );
  const [branch, setBranch] = useState(source?.type === "branch" ? source.branch : "");
  const [commit, setCommit] = useState(source?.type === "branch" ? (source.commit ?? "") : "");
  const [from, setFrom] = useState(
    targets.find((row) => source?.type === "promoted" && row.id === source.environment)?.name ??
      targets[0]?.name ??
      "",
  );
  const origin = targets.find((row) => row.name === from);
  const create = env === undefined;
  const title = create ? "Create environment" : "Change source";
  return (
    <>
      <Section title={create ? "New environment" : `${env.name} source`}>
        {create ? (
          <Field
            label="Environment name"
            placeholder="Name"
            value={name}
            onChangeText={setName}
            autoCapitalize="none"
            autoCorrect={false}
          />
        ) : null}
      </Section>
      <Menu label="Deploy from" choices={choices} value={mode} onChange={setMode} />
      <Section footer="This saves configuration without starting a deployment. Edit manifest-defined sources in TOML.">
        {mode === "Branch" ? (
          <Field
            label="Branch"
            placeholder="Branch"
            value={branch}
            onChangeText={setBranch}
            autoCapitalize="none"
            autoCorrect={false}
          />
        ) : null}
        {mode === "Branch" ? (
          <Field
            label="Commit"
            placeholder="Full commit (optional)"
            value={commit}
            onChangeText={setCommit}
            autoCapitalize="none"
            autoCorrect={false}
          />
        ) : null}
        {mode === "Promote" ? (
          targets.length === 0 ? (
            <Row title="No other environment" />
          ) : (
            <Menu
              label="Promote from"
              choices={targets.map((row) => row.name)}
              value={from}
              onChange={setFrom}
            />
          )
        ) : null}
        {mode === "Default" ? <Row title="Follow the application manifest" /> : null}
        <Button
          title={title}
          disabled={
            pending ||
            (create && name.trim() === "") ||
            (mode === "Branch" && (branch.trim() === "" || source?.type === "promoted")) ||
            (mode === "Promote" && origin === undefined) ||
            (!create && mode === "Default" && source?.type !== "promoted")
          }
          onPress={() => {
            const tracking = {
              branch: branch.trim(),
              ...(commit.trim() === "" ? {} : { commit: commit.trim() }),
            };
            const target =
              mode === "Promote" && origin !== undefined ? { promote_from: origin.id } : {};
            const message =
              mode === "Promote"
                ? `Promote from ${from}`
                : mode === "Branch"
                  ? `${branch.trim()} • ${commit.trim() === "" ? "branch head" : commit.trim()}`
                  : "Follow the application manifest";
            change(
              create
                ? {
                    kind: "create",
                    input: { name: name.trim(), ...(mode === "Branch" ? tracking : target) },
                  }
                : mode === "Branch"
                  ? { kind: "branch", env, ...tracking }
                  : {
                      kind: "source",
                      env,
                      ...(target.promote_from === undefined ? {} : { source: target.promote_from }),
                    },
              title,
              [name.trim(), message, "Nothing will deploy now."].filter(Boolean).join("\n"),
            );
          }}
        />
      </Section>
    </>
  );
}
