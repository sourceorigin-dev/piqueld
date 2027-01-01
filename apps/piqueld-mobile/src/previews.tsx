import { settle, type Schemas } from "@piqueld/client";
import { router } from "expo-router";
import { useState } from "react";
import { Alert, Keyboard } from "react-native";

import { deploymentLink } from "./browse.tsx";
import { useChange } from "./change.ts";
import { permitted, type Target } from "./commands.ts";
import { validDeploymentId, type Detail } from "./deployments.ts";
import { type ViewProfile } from "./profileScreen.tsx";
import { envelope, failure } from "./session.ts";
import { Button, Field, Row, Section } from "./ui.tsx";

type Action =
  | { branch: string; slot?: string }
  | { prune: string[] }
  | { id: string; action: "Delete" | "Redeploy" | { restore: string } };

function usePreview(profile: ViewProfile, application: string) {
  const { confirm: ask, sample, pending } = useChange(profile);
  const deploy = sample || permitted(profile, application, "previews:deploy");
  const remove = sample || permitted(profile, application, "previews:delete");
  function confirm(title: string, message: string, action: Action) {
    const deleting = "prune" in action || ("id" in action && action.action === "Delete");
    const warning = deleting
      ? "This permanently removes services, secrets and all preview volumes."
      : "A deployment can run code from the repository with access to preview secrets.";
    ask(
      title,
      `${message}\n\n${warning}`,
      deleting ? "Delete" : "Confirm",
      deleting,
      async (client, current, key, signal) => {
        if (
          !permitted(current, application, deleting ? "previews:delete" : "previews:deploy") ||
          !current.applications.some((app) => app.id === application && !app.delete_intent)
        )
          throw new Error("Check the application and your preview access.");
        const path = { id: application };
        const header = { "Idempotency-Key": key };
        if ("prune" in action) {
          const result = await settle(
            client.POST("/api/v1/applications/{id}/previews/prune", {
              signal,
              params: { path },
              body: { previews: action.prune },
            }),
          );
          if (!result.ok) throw failure(result.failure);
          const deleted = result.data.data;
          if (!Array.isArray(deleted)) throw new Error("Check previews before pruning again.");
          return { count: deleted.length };
        }
        if ("branch" in action) {
          const result = await settle(
            client.POST("/api/v1/applications/{id}/previews", {
              signal,
              params: { path, header },
              body: action,
            }),
          );
          if (!result.ok) throw failure(result.failure);
          const data = envelope(result.data);
          if (
            data?.preview.application_id !== application ||
            data.preview.kind?.type !== "preview" ||
            data.preview.kind.branch !== action.branch ||
            (data.preview.kind.slot ?? undefined) !== action.slot ||
            data.operation.environment_id !== data.preview.id
          )
            throw new Error("Check the preview list before trying again.");
          return { id: data.preview.id };
        }
        const params = { path: { id: action.id }, header };
        const result = await settle(
          action.action === "Delete"
            ? client.DELETE("/api/v1/previews/{id}", { signal, params })
            : action.action === "Redeploy"
              ? client.POST("/api/v1/previews/{id}/deploy", { signal, params })
              : client.POST("/api/v1/previews/{id}/restore", {
                  signal,
                  params,
                  body: { deployment: action.action.restore },
                }),
        );
        if (!result.ok) throw failure(result.failure);
        const data = envelope(result.data);
        if (data?.environment_id !== action.id || !validDeploymentId(data.operation_id))
          throw new Error("Check preview history before trying again.");
        return action.action === "Delete"
          ? { deleted: true }
          : { id: action.id, operation: data.operation_id };
      },
      (result) => {
        if ("count" in result)
          Alert.alert(
            "Deletion accepted",
            `${String(result.count)} previews with missing branches.`,
          );
        else if ("deleted" in result) {
          router.back();
          Alert.alert("Preview deletion accepted");
        } else deploymentLink(profile.id, application, result.id, result.operation).onPress();
      },
    );
  }
  return { deploy, remove, pending, confirm };
}

export function PreviewActions({
  profile,
  application,
  rows,
}: {
  profile: ViewProfile;
  application: string;
  rows: Schemas["PreviewView"][];
}) {
  const { deploy, remove, pending, confirm } = usePreview(profile, application);
  const [editing, setEditing] = useState(false);
  const [branch, setBranch] = useState("");
  const [slot, setSlot] = useState("");
  const gone = rows.filter((row) => row.branch.state === "gone" && !row.preview.delete_intent);
  const name = profile.applications.find((app) => app.id === application)?.name ?? application;
  return (
    <>
      {deploy ? (
        <Section
          {...(editing
            ? {
                footer:
                  "Use a pushed branch. A slot gives the same branch another independent preview.",
              }
            : {})}
        >
          <Row
            icon="plus.circle"
            title="New preview"
            expanded={editing}
            onPress={() => {
              setEditing(!editing);
            }}
          />
          {editing ? (
            <Field
              label="Branch"
              placeholder="Branch"
              autoCapitalize="none"
              autoCorrect={false}
              value={branch}
              onChangeText={setBranch}
            />
          ) : null}
          {editing ? (
            <Field
              label="Slot"
              placeholder="Slot (optional)"
              autoCapitalize="none"
              autoCorrect={false}
              value={slot}
              onChangeText={setSlot}
            />
          ) : null}
          {editing ? (
            <Button
              title="Create preview"
              primary
              disabled={pending || branch.trim() === ""}
              onPress={() => {
                Keyboard.dismiss();
                confirm(
                  "Create preview?",
                  [name, branch.trim(), slot.trim()].filter(Boolean).join(" / ") +
                    "\nAn existing preview opens without redeploying.",
                  { branch: branch.trim(), ...(slot.trim() === "" ? {} : { slot: slot.trim() }) },
                );
              }}
            />
          ) : null}
        </Section>
      ) : null}
      {remove && gone.length > 0 ? (
        <Section>
          <Button
            title={`Prune missing branches (${String(gone.length)})`}
            destructive
            disabled={pending}
            onPress={() => {
              confirm(
                "Delete these previews?",
                [name, ...gone.map((row) => row.preview.name)].join("\n"),
                { prune: gone.map((row) => row.preview.id) },
              );
            }}
          />
        </Section>
      ) : null}
    </>
  );
}

export function PreviewControls({
  profile,
  application,
  environment,
  detail,
}: { profile: ViewProfile; detail?: Detail } & Target) {
  const { deploy, remove, pending, confirm } = usePreview(profile, application.id);
  if (
    environment.kind?.type !== "preview" ||
    environment.delete_intent ||
    application.delete_intent
  )
    return null;
  const id = environment.id;
  const target = `${application.name} / ${environment.name}\n${environment.kind.branch}`;
  if (detail !== undefined)
    return deploy && detail.succeeded === true && !detail.current_target ? (
      <Section>
        <Button
          title="Restore preview deployment"
          destructive
          disabled={pending}
          onPress={() => {
            confirm(
              "Restore this preview?",
              `${target}\n${detail.operation.id}\nReuse the captured images and secret versions. Volumes stay unchanged. Jobs will not run.`,
              { id, action: { restore: detail.operation.id } },
            );
          }}
        />
      </Section>
    ) : null;
  return (
    <Section>
      <Row
        title={environment.kind.branch}
        value={environment.kind.slot ?? "Preview"}
        icon="arrow.triangle.branch"
      />
      {deploy ? (
        <Button
          title="Redeploy branch head"
          disabled={pending}
          onPress={() => {
            confirm("Deploy the latest commit?", `${target}\nThis replaces any local snapshot.`, {
              id,
              action: "Redeploy",
            });
          }}
        />
      ) : null}
      {remove ? (
        <Button
          title="Delete preview"
          destructive
          disabled={pending}
          onPress={() => {
            confirm("Delete preview?", target, { id, action: "Delete" });
          }}
        />
      ) : null}
    </Section>
  );
}
