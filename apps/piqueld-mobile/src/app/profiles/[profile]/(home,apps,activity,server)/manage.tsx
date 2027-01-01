import { router, Stack } from "expo-router";
import { useState } from "react";
import { Alert, Keyboard } from "react-native";

import { NEW, Unavailable, useItem, useSelection } from "@/browse.tsx";
import { useChange } from "@/change.ts";
import { permitted, type Target } from "@/commands.ts";
import { Menu } from "@/filters.tsx";
import { HeaderItems } from "@/header.tsx";
import { modify, type Edit } from "@/lifecycle.ts";
import { SavedManifest, type Saved } from "@/manifest.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { toast } from "@/toast.tsx";
import { Input, Button, Row, Section, Toggle } from "@/ui.tsx";

type Application = Target["application"];
type Environment = Target["environment"];

export default function Manage() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { application } = useSelection(profile);
  const { item } = useItem();
  if (application === undefined || application.delete_intent) return <Unavailable />;
  const environments = application.environments.filter(({ kind }) => kind?.type !== "preview");
  const props = { profile, application, environments };
  if (item === undefined) return <Overview {...props} />;
  if (item === NEW) return <NewEnvironment {...props} />;
  const environment = environments.find(({ id, delete_intent }) => id === item && !delete_intent);
  return environment === undefined ? (
    <Unavailable />
  ) : (
    <EnvironmentSettings {...props} environment={environment} />
  );
}

interface Props {
  profile: ViewProfile;
  application: Application;
  environments: Environment[];
}

interface Review {
  edit: Edit;
  title: string;
  message: string;
  verb?: string;
  destructive?: boolean;
  done: string | (() => void);
}

/** What this login may change about the application, and the way to change it. */
function useEdits(profile: ViewProfile, application: Application) {
  const { confirm, pending, sample } = useChange(profile);
  return {
    pending,
    write: sample || permitted(profile, application.id, "apps:write"),
    remove: sample || permitted(profile, application.id, "apps:delete"),
    telemetry: sample || permitted(profile, undefined, "telemetry:grant"),
    change: ({ edit, title, message, verb = "Save", destructive = false, done }: Review) => {
      Keyboard.dismiss();
      confirm(
        title,
        message,
        verb,
        destructive,
        (client, fresh, key, signal) => modify(client, fresh, application, edit, key, signal),
        done,
      );
    },
  };
}

/** Ask for a name to replace `before`, and hand on one that differs. */
function askName(before: string, accepted: (name: string) => void) {
  Alert.prompt(
    "New name",
    undefined,
    [
      { text: "Cancel", style: "cancel" },
      {
        text: "Continue",
        onPress: (value) => {
          const name = value?.trim() ?? "";
          if (name !== "" && name !== before) accepted(name);
        },
      },
    ],
    "plain-text",
    before,
  );
}

function Overview({ profile, application, environments }: Props) {
  const { open } = useItem();
  const { pending, write, remove, change } = useEdits(profile, application);
  const { name } = application;
  return (
    <>
      <HeaderItems
        items={[
          write
            ? {
                title: "Add environment",
                icon: "plus",
                run: () => {
                  open(NEW);
                },
              }
            : null,
        ]}
      />
      <Section title="Environments">
        {environments.length === 0 ? <Row title="No environments" /> : null}
        {environments.map((environment) => (
          <Row
            key={environment.id}
            title={environment.name}
            detail={describe(environment, environments)}
            {...(environment.delete_intent
              ? { value: "Deleting", tone: "pending" as const }
              : {
                  onPress: () => {
                    open(environment.id);
                  },
                })}
          />
        ))}
      </Section>
      {write || remove ? (
        <Section title={name}>
          {write ? (
            <Button
              title="Rename application"
              disabled={pending}
              onPress={() => {
                askName(name, (value) => {
                  change({
                    edit: { kind: "name", value },
                    title: `Rename ${name} to ${value}?`,
                    message: "Check anything that refers to the old name before you deploy.",
                    verb: "Rename",
                    done: `Renamed to ${value}`,
                  });
                });
              }}
            />
          ) : null}
          {remove ? (
            <Button
              title="Delete application"
              destructive
              disabled={pending}
              onPress={() => {
                change({
                  edit: { kind: "remove" },
                  title: `Delete ${name}?`,
                  message: `Removes ${environments.map((row) => row.name).join(", ")}, with their secrets and deployments, and every preview. Environment volumes detach and keep their data. Preview volumes are deleted.`,
                  verb: "Delete",
                  destructive: true,
                  done: () => {
                    router.dismissTo({
                      pathname: "/profiles/[profile]/applications",
                      params: { profile: profile.id },
                    });
                    toast(`Deleting ${name}`, "pending");
                  },
                });
              }}
            />
          ) : null}
        </Section>
      ) : null}
    </>
  );
}

/** Where an environment’s deployments come from, in a few words. */
function describe({ source }: Environment, environments: Environment[]) {
  switch (source.type) {
    case "promoted":
      return `Promoted from ${environments.find(({ id }) => id === source.environment)?.name ?? source.environment}`;
    case "branch":
      return [`Follows ${source.branch}`, source.commit].filter(Boolean).join(" at ");
    case "saved":
      return "Uses the saved manifest";
  }
}

function EnvironmentSettings({
  profile,
  application,
  environments,
  environment,
}: Props & { environment: Environment }) {
  const { pending, write, remove, telemetry, change } = useEdits(profile, application);
  const { source, name } = environment;
  const sync = environment.sync === true;
  return (
    <>
      <Stack.Screen options={{ title: name }} />
      {write ? (
        <Source
          key={JSON.stringify(source)}
          env={environment}
          list={environments}
          change={change}
          pending={pending}
        />
      ) : (
        <Section title="Deploys from">
          <Row title={describe(environment, environments)} />
        </Section>
      )}
      {(write && source.type === "branch" && (source.commit ?? "") === "") || telemetry ? (
        <Section>
          {write && source.type === "branch" && (source.commit ?? "") === "" ? (
            <Toggle
              title="Deploy on push"
              detail={`Deploys ${source.branch} as it changes, once the repository syncs`}
              value={sync}
              disabled={pending}
              onChange={(enabled) => {
                change({
                  edit: { kind: "sync", env: environment, enabled },
                  title: enabled ? `Deploy ${name} on push?` : `Stop deploying ${name} on push?`,
                  message: enabled
                    ? `Every push to ${source.branch} can deploy it.`
                    : "It deploys only when someone asks.",
                  verb: enabled ? "Turn on" : "Turn off",
                  done: enabled ? "Pushes deploy this environment" : "Pushes no longer deploy it",
                });
              }}
            />
          ) : null}
          {telemetry ? (
            <Toggle
              title="Receives telemetry"
              detail="Gets every application’s logs, metrics and traces"
              value={environment.telemetry === true}
              disabled={pending}
              onChange={(enabled) => {
                change({
                  edit: { kind: "telemetry", env: environment, enabled },
                  title: enabled
                    ? `Send telemetry to ${name}?`
                    : `Stop sending telemetry to ${name}?`,
                  message: enabled
                    ? "Its receiving service restarts, then gets telemetry from every application."
                    : "Its receiving service restarts without it.",
                  verb: enabled ? "Send" : "Stop",
                  destructive: true,
                  done: enabled ? "Telemetry turned on" : "Telemetry turned off",
                });
              }}
            />
          ) : null}
        </Section>
      ) : null}
      <SavedManifest profile={profile} application={application}>
        {(saved) => (
          <Policies
            environment={environment}
            saved={saved}
            pending={pending}
            write={write && saved.generation === application.generation}
            change={change}
          />
        )}
      </SavedManifest>
      {remove ? (
        <Section>
          {write ? (
            <Button
              title="Rename environment"
              destructive
              disabled={pending}
              onPress={() => {
                askName(name, (value) => {
                  change({
                    edit: { kind: "rename", env: environment, name: value },
                    title: `Recreate ${name} as ${value}?`,
                    message:
                      "Renaming deletes its services, secrets and deployment history, detaches its volumes, and creates an undeployed environment. This can’t be undone.",
                    verb: "Delete and recreate",
                    destructive: true,
                    done: () => {
                      router.back();
                      toast(`Recreating ${name} as ${value}`, "pending");
                    },
                  });
                });
              }}
            />
          ) : null}
          <Button
            title="Delete environment"
            destructive
            disabled={pending}
            onPress={() => {
              change({
                edit: { kind: "delete", env: environment },
                title: `Delete ${name}?`,
                message:
                  "Removes its services, secrets and deployment history. Its volumes detach and keep their data.",
                verb: "Delete",
                destructive: true,
                done: () => {
                  router.back();
                  toast(`Deleting ${name}`, "pending");
                },
              });
            }}
          />
        </Section>
      ) : null}
    </>
  );
}

type Change = (review: Review) => void;

const PRIVATE = "Tailnet only";
const PER_ROUTE = "As each route says";

/** Who can reach an environment’s routes, and what happens when a rollout fails. */
function Policies({
  environment,
  saved,
  pending,
  write,
  change,
}: {
  environment: Environment;
  saved: Saved;
  pending: boolean;
  write: boolean;
  change: Change;
}) {
  const config = saved.policies?.[environment.name];
  const promoted = environment.source.type === "promoted";
  const rollbacks = {
    [promoted ? "Default (automatic)" : "Default (manual)"]: null,
    Automatic: "automatic",
    Manual: "manual",
  } as const;
  const visibility = config?.visibility === "private" ? PRIVATE : PER_ROUTE;
  const current = config?.rollback ?? null;
  const rollback = Object.entries(rollbacks).find(([, value]) => value === current)?.[0] ?? "";
  const effect = promoted
    ? "Applies to the next release you promote."
    : "Applies to the next deployment.";
  if (!write)
    return (
      <Section title="Rollouts">
        <Row title="Routes" value={visibility} />
        <Row title="Rollback" value={rollback} />
      </Section>
    );
  return (
    <Section
      title="Rollouts"
      footer={`Automatic rollback restores the last good deployment after a failed rollout. ${effect}`}
    >
      <Menu
        label="Routes"
        choices={[PER_ROUTE, PRIVATE]}
        value={visibility}
        onChange={(choice) => {
          if (pending || choice === visibility) return;
          const hidden = choice === PRIVATE;
          change({
            edit: {
              kind: "visibility",
              env: environment,
              value: hidden ? "private" : "public",
            },
            title: hidden ? "Keep every route on the tailnet?" : "Follow each route’s visibility?",
            message: `${hidden ? "Only tailnet devices will reach them." : "Public routes will be reachable from the internet."} ${effect}`,
            done: "Saved. Deploy to apply it.",
          });
        }}
      />
      <Menu
        label="Rollback"
        choices={Object.keys(rollbacks)}
        value={rollback}
        onChange={(choice) => {
          if (pending || choice === rollback) return;
          const value = rollbacks[choice as keyof typeof rollbacks] ?? null;
          change({
            edit: { kind: "rollback", env: environment, value },
            title: "Change rollback?",
            message: `${
              (value ?? (promoted ? "automatic" : "manual")) === "automatic"
                ? "A failed rollout restores the last good deployment. Volumes and migrations stay as they are."
                : "A failed rollout stays degraded until you deploy or restore it."
            } ${effect}`,
            done: "Saved. Deploy to apply it.",
          });
        }}
      />
    </Section>
  );
}

function NewEnvironment({ profile, application, environments }: Props) {
  const { pending, write, change } = useEdits(profile, application);
  if (!write) return <Unavailable />;
  return (
    <>
      <Stack.Screen options={{ title: "New environment" }} />
      <Source env={undefined} list={environments} change={change} pending={pending} />
    </>
  );
}

const modes = ["Saved manifest", "A branch", "Another environment"] as const;

/** Where a new or existing environment deploys from. */
function Source({
  list,
  env,
  change,
  pending,
}: {
  list: Environment[];
  env: Environment | undefined;
  change: Change;
  pending: boolean;
}) {
  const targets = list.filter((row) => row.id !== env?.id && !row.delete_intent);
  const source = env?.source;
  const promoted = source?.type === "promoted";
  const following = source?.type === "branch" ? source : undefined;
  const original = promoted ? modes[2] : following === undefined ? modes[0] : modes[1];
  const origin0 = targets.find((row) => promoted && row.id === source.environment)?.name;
  const [draft, setName] = useState("");
  const [mode, setMode] = useState<(typeof modes)[number]>(original);
  const [branch, setBranch] = useState(following?.branch ?? "");
  const [commit, setCommit] = useState(following?.commit ?? "");
  const [from, setFrom] = useState(origin0 ?? targets[0]?.name ?? "");
  const origin = targets.find((row) => row.name === from);
  const name = env?.name ?? draft.trim();
  const tracking = {
    branch: branch.trim(),
    ...(commit.trim() === "" ? {} : { commit: commit.trim() }),
  };
  const unchanged =
    env !== undefined &&
    mode === original &&
    (mode === modes[0] ||
      (mode === modes[1]
        ? tracking.branch === following?.branch && commit.trim() === (following.commit ?? "")
        : from === origin0));
  const impossible =
    env !== undefined &&
    ((mode === modes[1] && promoted) || (mode === modes[0] && following !== undefined));
  const target = mode === modes[2] && origin !== undefined ? { promote_from: origin.id } : {};
  const edit: Edit =
    env === undefined
      ? { kind: "create", input: { name, ...(mode === modes[1] ? tracking : target) } }
      : mode === modes[1]
        ? { kind: "branch", env, ...tracking }
        : {
            kind: "source",
            env,
            ...(target.promote_from === undefined ? {} : { source: target.promote_from }),
          };
  return (
    <>
      <Section
        title={env === undefined ? "Environment" : "Deploys from"}
        footer={
          impossible
            ? promoted
              ? "Save it as Saved manifest first. Then you can choose a branch."
              : "Environments follow a branch while the application is connected to Git."
            : mode === modes[0]
              ? "Deploys the configuration saved in piqueld."
              : mode === modes[1]
                ? "Deploys the manifest on this branch, or at one commit of it."
                : "Takes releases that already ran in the other environment."
        }
      >
        {env === undefined ? (
          <Input label="Name" placeholder="staging" value={draft} onChangeText={setName} />
        ) : null}
        <Menu
          label={env === undefined ? "Deploys from" : "Source"}
          choices={targets.length === 0 ? modes.slice(0, 2) : modes}
          value={mode}
          onChange={setMode}
        />
        {mode === modes[1] ? (
          <Input label="Branch" placeholder="main" value={branch} onChangeText={setBranch} />
        ) : null}
        {mode === modes[1] ? (
          <Input
            label="Commit (optional)"
            placeholder="Newest on the branch"
            value={commit}
            onChangeText={setCommit}
          />
        ) : null}
        {mode === modes[2] ? (
          <Menu
            label="Environment"
            choices={targets.map((row) => row.name)}
            value={from}
            onChange={setFrom}
          />
        ) : null}
      </Section>
      {unchanged ? null : (
        <Section>
          <Button
            primary
            title={env === undefined ? "Create environment" : "Save source"}
            disabled={
              pending ||
              impossible ||
              name === "" ||
              (mode === modes[1] && tracking.branch === "") ||
              (mode === modes[2] && origin === undefined)
            }
            onPress={() => {
              change({
                edit,
                title: env === undefined ? `Create ${name}?` : `Change where ${name} comes from?`,
                message: `${
                  mode === modes[1]
                    ? `It follows ${tracking.branch}${tracking.commit === undefined ? "" : ` at ${tracking.commit}`}.`
                    : mode === modes[2]
                      ? `It takes releases from ${from}.`
                      : "It uses the saved manifest."
                } Nothing deploys now.`,
                verb: env === undefined ? "Create" : "Save",
                done: () => {
                  if (env === undefined) router.back();
                  toast(env === undefined ? `Created ${name}` : "Source saved");
                },
              });
            }}
          />
        </Section>
      )}
    </>
  );
}
