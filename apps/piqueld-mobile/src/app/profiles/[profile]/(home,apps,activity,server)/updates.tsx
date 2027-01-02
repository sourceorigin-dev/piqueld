import type { Schemas } from "@piqueld/client";
import { router } from "expo-router";

import { Read } from "@/browse.tsx";
import { useChange } from "@/change.ts";
import { Changes } from "@/changes.tsx";
import { permitted } from "@/commands.ts";
import { HeaderItems } from "@/header.tsx";
import {
  activeRun,
  perform,
  runSteps,
  runTitle,
  runTone,
  updates,
  type Status,
  type Task,
} from "@/maintenance.ts";
import { ProfileScreen, refresh, useOpenProfile, type ViewProfile } from "@/profileScreen.tsx";
import { breakingCount, groups, versionName } from "@/releaseNotes.ts";
import { sampleUpdates } from "@/sample.ts";
import { dateTime, since } from "@/time.ts";
import { toast } from "@/toast.tsx";
import { Button, Headline, plural, Row, Section } from "@/ui.tsx";

export default function Updates() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  return (
    <Read<Status>
      profile={profile}
      resource="updates"
      label="updates"
      load={updates}
      sample={() => sampleUpdates}
    >
      {(status) => {
        const run = activeRun(status);
        return run === undefined ? (
          <Build profile={profile} status={status} />
        ) : (
          <Progress run={run} current={status.current.number} />
        );
      }}
    </Read>
  );
}

/** How far the update in progress is. The daemon stops answering for part of it. */
function Progress({ run, current }: { run: Schemas["UpdateRun"]; current: string }) {
  const { update } = useOpenProfile();
  const { steps, step } = runSteps(run, current);
  const stalled = update?.stalled === true;
  const back = run.phase === "rolling_back";
  return (
    <>
      <Headline
        title={runTitle(run)}
        tone={stalled || back ? "warn" : "pending"}
        detail={
          stalled
            ? "piqueld hasn’t answered for over two minutes. On the host, run journalctl -u piqueld-update to see why."
            : back
              ? "The new build didn’t start, so piqueld is going back to the previous one."
              : "piqueld restarts and reconnects by itself. Your applications keep running."
        }
      />
      <Section>
        {steps.map((title, i) => (
          <Row
            key={title}
            title={title}
            busy={i === step}
            {...(i < step ? { value: "Done", tone: "ok" as const } : {})}
          />
        ))}
      </Section>
    </>
  );
}

/** The running build, the next one, and the ways back. */
function Build({ profile, status }: { profile: ViewProfile; status: Status }) {
  const { confirm, pending, send, sample } = useChange(profile);
  const operate = sample || permitted(profile, undefined, "system:operate");
  const manage = operate && status.install === "script";
  const latest = status.latest?.version.number;
  const [newest, ...skipped] = status.available ? (status.release_notes ?? []) : [];
  const summary = newest === undefined ? [] : groups(newest);
  const breaking = newest === undefined ? 0 : breakingCount(newest);
  const allBreaking = skipped.reduce((count, note) => count + breakingCount(note), breaking);
  const rollback = status.backups?.find((item) => item.name === status.rollback_restores);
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
  const read = (note: Schemas["ReleaseNotes"]) => () => {
    router.push({
      pathname: "/profiles/[profile]/release-notes",
      params: { profile: profile.id, version: note.version.number },
    });
  };
  function check() {
    void send(
      start("Check"),
      ({ error, available, latest: found }) => {
        if (typeof error === "string") toast(error, "bad");
        else
          toast(
            available && found !== undefined && found !== null
              ? `${versionName(found.version.number)} is available`
              : "piqueld is up to date",
          );
      },
      () => status,
    );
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
          ? `Update to ${versionName(version ?? "")}?`
          : `Roll back to ${versionName(version ?? "")}?`,
      backup !== undefined
        ? `The database returns to ${dateTime(backup.created_at_ms)} and ${version ?? "piqueld"} starts. Every change since then is lost. Application volumes aren’t restored.`
        : [
            "piqueld restarts. Your applications keep running.",
            task === "Update" && allBreaking > 0
              ? `Read the ${plural(allBreaking, "breaking change")} since ${versionName(status.current.number)} first.`
              : null,
          ]
            .filter(Boolean)
            .join(" "),
      backup !== undefined ? "Restore" : task === "Update" ? "Update" : "Roll back",
      task !== "Update",
      start(task),
      ({ error }) => {
        if (typeof error === "string") toast(error, "bad");
        else toast("Started", "pending");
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
                disabled: pending,
                run: check,
              }
            : null,
        ]}
      />
      <Headline
        title={
          status.available && latest !== undefined
            ? `${versionName(latest)} is available`
            : failed
              ? "The last check failed"
              : "Up to date"
        }
        tone={failed ? "bad" : status.available ? "pending" : "ok"}
        detail={[
          status.error,
          `Running ${versionName(status.current.number)} from the ${status.channel} channel.`,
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
            title={`Update to ${versionName(latest)}`}
            disabled={pending}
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
      {newest === undefined ? null : (
        <>
          {breaking === 0 ? null : (
            <Section>
              <Row
                title={plural(breaking, "breaking change")}
                detail="Read before you update"
                icon="exclamationmark.triangle"
                onPress={read(newest)}
              />
            </Section>
          )}
          {summary
            .filter(({ title }) => title === "Highlights")
            .map(({ changes }) => (
              <Changes key="highlights" title="What’s new" changes={changes} />
            ))}
          <Section {...(summary.length === 0 ? { title: "What’s new" } : {})}>
            <Row title="All release notes" icon="doc.text" onPress={read(newest)} />
          </Section>
        </>
      )}
      {skipped.length === 0 ? null : (
        <Section title="Also in this update">
          {skipped.map((note) => {
            const count = breakingCount(note);
            return (
              <Row
                key={note.version.number}
                title={versionName(note.version.number)}
                {...(count === 0 ? {} : { detail: plural(count, "breaking change") })}
                onPress={read(note)}
              />
            );
          })}
        </Section>
      )}
      {run === undefined ? null : (
        <Section title="Last update">
          <Row
            title={runTitle(run)}
            detail={[dateTime(run.finished_at_ms ?? run.started_at_ms), run.message]
              .filter(Boolean)
              .join("\n")}
            tone={runTone(run)}
            value={run.state === "failed" ? "Failed" : "Done"}
          />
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
          <Row title="Previous build" value={versionName(status.previous)} />
          {manage ? (
            <Button
              destructive
              title={`Roll back to ${versionName(status.previous)}`}
              disabled={
                pending || (typeof status.rollback_restores === "string" && rollback === undefined)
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
              detail={`Taken by ${versionName(backup.taken_by)}`}
              {...(manage && !pending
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
