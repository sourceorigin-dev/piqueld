import { useState } from "react";

import { Read } from "@/browse.tsx";
import { useChange } from "@/change.ts";
import { permitted } from "@/commands.ts";
import { HeaderItems } from "@/header.tsx";
import { perform, updates, type Status, type Task } from "@/maintenance.ts";
import { refresh, ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { dateTime, since } from "@/time.ts";
import { toast } from "@/toast.tsx";
import { Button, Headline, Row, Section } from "@/ui.tsx";

const demo: Status = {
  current: { number: "0.2.0" },
  channel: "stable",
  available: true,
  checks: true,
  install: "script",
  latest: {
    version: { number: "0.3.0" },
    archive_sha256: "sample",
    archive_url: "",
    notes_url: "",
  },
  previous: "0.1.0",
  checked_at_ms: Date.now() - 60000,
  backups: [
    {
      name: "pre-41-example",
      created_at_ms: Date.now() - 86400000,
      taken_by: "0.1.0",
      schema_version: 41,
    },
  ],
  rollback_restores: "pre-41-example",
  release_notes: [
    {
      version: { number: "0.3.0" },
      sections: [
        {
          heading: "Example changes",
          changes: ["Improved deployment history", "New traffic reports"],
        },
      ],
    },
  ],
};
export default function Updates() {
  return <ProfileScreen content={Content} />;
}

/** How often to ask about an update that is running, in milliseconds. */
const RUNNING_MS = 4000;

function busy({ run }: Status) {
  return run !== undefined && run !== null && typeof run.finished_at_ms !== "number";
}

function Content({ profile }: { profile: ViewProfile }) {
  return (
    <Read<Status>
      profile={profile}
      resource="updates"
      label="updates"
      load={updates}
      sample={() => demo}
      interval={(status) => (busy(status) ? RUNNING_MS : false)}
    >
      {(status) => <Build profile={profile} status={status} />}
    </Read>
  );
}

/** The running build, the next one, and the ways back. */
function Build({ profile, status }: { profile: ViewProfile; status: Status }) {
  const { confirm, pending, send, sample } = useChange(profile);
  const [notes, show] = useState(false);
  const operate = sample || permitted(profile, undefined, "system:operate");
  const manage = operate && status.install === "script";
  const latest = status.latest?.version.number;
  const rollback = status.backups?.find((item) => item.name === status.rollback_restores);
  const active = busy(status);
  const blocked = pending || active;
  const failed = typeof status.error === "string";
  const run = status.run ?? undefined;
  const start =
    (task: Task) =>
    async (...[client, current, , signal]: Parameters<Parameters<typeof send<Status>>[0]>) => {
      if (!permitted(current, undefined, "system:operate"))
        throw new Error("You need system:operate.");
      const result = await perform(client, signal, status, task);
      await refresh(profile.id);
      return result;
    };
  function check() {
    void send(start("Check"), ({ error, available, latest: found }) => {
      if (typeof error === "string") toast(error, "bad");
      else
        toast(
          available && found !== undefined && found !== null
            ? `${found.version.number} is available`
            : "piqueld is up to date",
        );
    });
  }
  function change(task: Exclude<Task, "Check">) {
    const backup = typeof task === "object" ? task : undefined;
    const version =
      backup !== undefined && backup.name !== status.rollback_restores
        ? status.current.number
        : task === "Update"
          ? latest
          : status.previous;
    confirm(
      backup !== undefined
        ? "Restore this backup?"
        : task === "Update"
          ? `Update to ${version ?? ""}?`
          : `Roll back to ${version ?? ""}?`,
      backup !== undefined
        ? `The database returns to ${dateTime(backup.created_at_ms)} and ${version ?? "piqueld"} starts. Every change since then is lost. Application volumes aren’t restored.`
        : "piqueld restarts. Your applications keep running.",
      backup !== undefined ? "Restore" : task === "Update" ? "Update" : "Roll back",
      task !== "Update",
      start(task),
      ({ error }) => {
        if (typeof error === "string") toast(error, "bad");
        else toast("Started. piqueld restarts shortly.", "pending");
      },
    );
  }
  return (
    <>
      <HeaderItems
        items={[
          operate
            ? {
                title: "Check for updates",
                icon: "arrow.clockwise",
                disabled: blocked,
                run: check,
              }
            : null,
        ]}
      />
      <Headline
        title={
          status.available && latest !== undefined
            ? `${latest} is available`
            : failed
              ? "The last check failed"
              : "Up to date"
        }
        tone={failed ? "bad" : status.available ? "pending" : "ok"}
        detail={[
          status.error,
          `Running ${status.current.number} from the ${status.channel} channel.`,
          typeof status.checked_at_ms === "number"
            ? `Checked ${since(status.checked_at_ms)}.`
            : "Not checked yet.",
        ]
          .filter(Boolean)
          .join(" ")}
      />
      {manage && status.available && latest !== undefined ? (
        <Section>
          <Button
            primary
            title={active ? "Updating…" : `Update to ${latest}`}
            disabled={blocked}
            onPress={() => {
              change("Update");
            }}
          />
        </Section>
      ) : null}
      {status.install === "script" ? null : (
        <Section>
          <Row
            title="Update from the host"
            icon="terminal"
            detail={`This is a ${status.install} installation, which piqueld doesn’t update itself.`}
          />
        </Section>
      )}
      {run === undefined ? null : (
        <Section title={active ? "In progress" : "Last run"}>
          <Row
            title={run.action}
            value={run.state}
            busy={active}
            detail={[run.phase, run.message].filter(Boolean).join("\n")}
          />
        </Section>
      )}
      {(status.release_notes?.length ?? 0) === 0 ? null : (
        <Section title="Release notes">
          {(notes ? status.release_notes : status.release_notes?.slice(0, 1))?.map((note) => (
            <Row
              key={note.version.number}
              title={note.version.number}
              detail={[
                ...note.sections.flatMap(({ heading, changes }) => [
                  heading,
                  ...changes.map((line) => `• ${line}`),
                ]),
                ...(note.changelog ?? []).map((line) => `• ${line}`),
              ]
                .filter(Boolean)
                .join("\n")}
            />
          ))}
          {!notes && (status.release_notes?.length ?? 0) > 1 ? (
            <Button
              title="Show earlier releases"
              onPress={() => {
                show(true);
              }}
            />
          ) : null}
        </Section>
      )}
      {typeof status.previous === "string" ? (
        <Section
          title="Roll back"
          footer={
            typeof status.rollback_restores === "string"
              ? "The older build can’t read today’s database, so its backup is restored and later changes are lost."
              : "Keeps the current database."
          }
        >
          <Row title="Previous build" value={status.previous} />
          {manage ? (
            <Button
              destructive
              title={`Roll back to ${status.previous}`}
              disabled={
                blocked || (typeof status.rollback_restores === "string" && rollback === undefined)
              }
              onPress={() => {
                change(rollback ?? "Roll back");
              }}
            />
          ) : null}
        </Section>
      ) : null}
      {(status.backups?.length ?? 0) > 0 ? (
        <Section
          title="Database backups"
          footer="piqueld backs up its database before each update. Restoring one loses every later change."
        >
          {status.backups?.map((backup) => (
            <Row
              key={backup.name}
              title={dateTime(backup.created_at_ms)}
              detail={`Taken by ${backup.taken_by}`}
              {...(manage && !blocked
                ? {
                    hint: "Restores this backup",
                    onPress: () => {
                      change(backup);
                    },
                  }
                : {})}
            />
          ))}
        </Section>
      ) : null}
    </>
  );
}
