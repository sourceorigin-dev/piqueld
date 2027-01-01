import { useState } from "react";
import { Alert } from "react-native";

import { Read } from "../../../browse.tsx";
import { useChange } from "../../../change.ts";
import { permitted } from "../../../commands.ts";
import { perform, updates, type Status, type Task } from "../../../maintenance.ts";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { Button, Headline, Row, Section } from "../../../ui.tsx";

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
function Content({ profile }: { profile: ViewProfile }) {
  const { confirm, pending, sample } = useChange(profile);
  const [notes, show] = useState(false);
  const operate = sample || permitted(profile, undefined, "system:operate");
  function action(status: Status, task: Task) {
    const restore = typeof task === "object";
    const verb = restore ? "Restore" : task;
    const destination = restore
      ? task.name === status.rollback_restores
        ? status.previous
        : status.current.number
      : task === "Update"
        ? status.latest?.version.number
        : status.previous;
    const warning = restore
      ? `Restore ${task.name} from ${new Date(task.created_at_ms).toLocaleString()} and start ${destination ?? ""}. Every later database change will be lost. Application volumes are not restored.`
      : task === "Check"
        ? "Contact the update channel for the newest release."
        : `Restart piqueld on ${destination ?? ""}. Check your backups before continuing.`;
    confirm(
      `${verb} piqueld?`,
      warning,
      verb,
      task !== "Check",
      async (client, current, _, signal) => {
        if (!permitted(current, undefined, "system:operate"))
          throw new Error("You need system:operate.");
        return perform(client, signal, status, task);
      },
      (result) => {
        Alert.alert(
          task === "Check" ? "Check complete" : "Request accepted",
          result.error ??
            (task === "Check"
              ? (result.latest?.version.number ?? "No release available")
              : "After the restart, refresh and check the running version."),
        );
      },
    );
  }
  return (
    <Read<Status>
      profile={profile}
      sensitive
      resource="updates"
      label="updates"
      load={updates}
      sample={() => demo}
    >
      {(status) => {
        const latest = status.latest?.version.number;
        const manage = operate && status.install === "script";
        const rollback = status.backups?.find((item) => item.name === status.rollback_restores);
        const active =
          status.run !== undefined &&
          status.run !== null &&
          typeof status.run.finished_at_ms !== "number";
        return (
          <>
            <Headline
              title={`piqueld ${status.current.number}`}
              tone={typeof status.error === "string" ? "bad" : status.available ? "pending" : "ok"}
              detail={status.error ?? `${status.channel} • ${status.install} installation`}
            />
            <Section title="Updates">
              <Row
                title="Newest build"
                value={latest ?? "Unknown"}
                detail={
                  typeof status.checked_at_ms === "number"
                    ? `Checked ${new Date(status.checked_at_ms).toLocaleString()}`
                    : "Not checked yet"
                }
              />
              {status.run !== undefined && status.run !== null ? (
                <Row
                  title={status.run.action}
                  value={status.run.state}
                  detail={[status.run.phase, status.run.message].filter(Boolean).join("\n")}
                />
              ) : null}
              {(status.release_notes?.length ?? 0) > 0 ? (
                <Row
                  title="Release notes"
                  expanded={notes}
                  onPress={() => {
                    show(!notes);
                  }}
                />
              ) : null}
              {notes
                ? status.release_notes?.map((note) => (
                    <Row
                      key={note.version.number}
                      title={note.version.number}
                      detail={[
                        ...note.sections.flatMap((section) => [
                          section.heading,
                          ...section.changes,
                        ]),
                        ...(note.changelog ?? []),
                      ]
                        .filter(Boolean)
                        .join("\n")}
                    />
                  ))
                : null}
              {operate ? (
                <Button
                  title="Check for updates"
                  disabled={pending || active}
                  onPress={() => {
                    action(status, "Check");
                  }}
                />
              ) : null}
              {manage && status.available && latest !== undefined ? (
                <Button
                  primary
                  title={`Update to ${latest}`}
                  disabled={pending || active}
                  onPress={() => {
                    action(status, "Update");
                  }}
                />
              ) : null}
            </Section>
            {typeof status.previous === "string" ? (
              <Section title="Rollback">
                <Row
                  title="Previous build"
                  value={status.previous}
                  detail={
                    typeof status.rollback_restores === "string"
                      ? `Requires backup ${status.rollback_restores}. Later database changes will be lost.`
                      : "Keeps the current database."
                  }
                />
                {manage ? (
                  <Button
                    destructive
                    title={rollback !== undefined ? "Restore and roll back" : "Roll back"}
                    disabled={
                      pending ||
                      active ||
                      (typeof status.rollback_restores === "string" && rollback === undefined)
                    }
                    onPress={() => {
                      action(status, rollback ?? "Roll back");
                    }}
                  />
                ) : null}
              </Section>
            ) : null}
            {(status.backups?.length ?? 0) > 0 ? (
              <Section
                title="Database backups"
                footer="Restoring a backup discards all later database changes."
              >
                {status.backups?.map((backup) => (
                  <Row
                    key={backup.name}
                    title={new Date(backup.created_at_ms).toLocaleString()}
                    detail={`${backup.name} • Schema ${String(backup.schema_version)}`}
                    {...(manage && !pending && !active
                      ? {
                          hint: "Review a database restore",
                          onPress: () => {
                            action(status, backup);
                          },
                        }
                      : {})}
                  />
                ))}
              </Section>
            ) : null}
          </>
        );
      }}
    </Read>
  );
}
