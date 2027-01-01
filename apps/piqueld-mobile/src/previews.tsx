import { settle, type Schemas } from "@piqueld/client";
import { router } from "expo-router";
import { useState } from "react";
import { Keyboard } from "react-native";

import { deploymentLink, Unavailable } from "./browse.tsx";
import { useChange } from "./change.ts";
import { permitted, type Target } from "./commands.ts";
import { validDeploymentId, type Detail } from "./deployments.ts";
import { HeaderItems, type Action } from "./header.tsx";
import { Input } from "./integration.tsx";
import { type ViewProfile } from "./profileScreen.tsx";
import { envelope, failure } from "./session.ts";
import { toast } from "./toast.tsx";
import { Button, Section } from "./ui.tsx";

type Change =
  | { branch: string; slot?: string }
  | { prune: string[] }
  | { id: string; action: "Delete" | "Redeploy" | { restore: string } };

function usePreview(profile: ViewProfile, application: string) {
  const { confirm: ask, sample, pending } = useChange(profile);
  const deploy = sample || permitted(profile, application, "previews:deploy");
  const remove = sample || permitted(profile, application, "previews:delete");
  function confirm(title: string, message: string, action: Change) {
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
          toast(`Deleting ${String(result.count)} ${result.count === 1 ? "preview" : "previews"}`);
        else if ("deleted" in result) {
          router.back();
          toast("Deleting the preview");
        } else {
          if ("branch" in action) router.back();
          deploymentLink(profile.id, application, result.id, result.operation).onPress();
        }
      },
    );
  }
  return { deploy, remove, pending, confirm };
}

/** Delete the previews whose branches are gone, and what the header offers. */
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
  const gone = rows.filter((row) => row.branch.state === "gone" && !row.preview.delete_intent);
  const name = profile.applications.find((app) => app.id === application)?.name ?? application;
  return (
    <>
      <HeaderItems
        items={[
          deploy
            ? {
                title: "New preview",
                icon: "plus",
                run: () => {
                  router.push({
                    pathname: "/profiles/[profile]/applications/[application]/new-preview",
                    params: { profile: profile.id, application },
                  });
                },
              }
            : null,
        ]}
      />
      {remove && gone.length > 0 ? (
        <Section footer="Their branches no longer exist in the repository.">
          <Button
            title={`Delete ${String(gone.length)} stale ${gone.length === 1 ? "preview" : "previews"}`}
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

/** Choose the branch of a new preview. */
export function NewPreview({
  profile,
  application,
}: {
  profile: ViewProfile;
  application: Target["application"];
}) {
  const { deploy, pending, confirm } = usePreview(profile, application.id);
  const [branch, setBranch] = useState("");
  const [slot, setSlot] = useState("");
  const chosen = { branch: branch.trim(), slot: slot.trim() };
  if (!deploy) return <Unavailable />;
  return (
    <>
      <Section footer="Use a branch that is pushed. A slot gives the same branch another, separate preview.">
        <Input label="Branch" autoFocus value={branch} onChangeText={setBranch} />
        <Input label="Slot (optional)" value={slot} onChangeText={setSlot} />
      </Section>
      <Section>
        <Button
          title={pending ? "Creating…" : "Create preview"}
          primary
          disabled={pending || chosen.branch === ""}
          onPress={() => {
            Keyboard.dismiss();
            confirm(
              "Create preview?",
              [application.name, chosen.branch, chosen.slot].filter(Boolean).join(" / ") +
                "\nAn existing preview opens without redeploying.",
              {
                branch: chosen.branch,
                ...(chosen.slot === "" ? {} : { slot: chosen.slot }),
              },
            );
          }}
        />
      </Section>
    </>
  );
}

/** What someone can do with a preview, for its header menu. */
export function usePreviewActions(
  profile: ViewProfile,
  { application, environment }: Target,
): { pending: boolean; actions: Action[] } {
  const { deploy, remove, pending, confirm } = usePreview(profile, application.id);
  const { id, kind } = environment;
  if (kind?.type !== "preview" || environment.delete_intent || application.delete_intent)
    return { pending, actions: [] };
  const target = `${application.name} / ${environment.name}\n${kind.branch}`;
  return {
    pending,
    actions: [
      ...(deploy
        ? [
            {
              title: "Redeploy branch head",
              icon: "arrow.up.circle" as const,
              run: () => {
                confirm(
                  "Deploy the latest commit?",
                  `${target}\nThis replaces any local snapshot.`,
                  { id, action: "Redeploy" },
                );
              },
            },
          ]
        : []),
      ...(remove
        ? [
            {
              title: "Delete preview",
              icon: "trash" as const,
              destructive: true,
              run: () => {
                confirm("Delete preview?", target, { id, action: "Delete" });
              },
            },
          ]
        : []),
    ],
  };
}

/** Restore an earlier deployment of a preview, when it succeeded and another one runs. */
export function PreviewRestore({
  profile,
  application,
  environment,
  detail,
}: { profile: ViewProfile; detail: Detail } & Target) {
  const { deploy, pending, confirm } = usePreview(profile, application.id);
  const { id, kind } = environment;
  if (
    kind?.type !== "preview" ||
    environment.delete_intent ||
    application.delete_intent ||
    !deploy ||
    detail.succeeded !== true ||
    detail.current_target
  )
    return null;
  return (
    <Section>
      <Button
        title="Restore this deployment"
        destructive
        disabled={pending}
        onPress={() => {
          confirm(
            "Restore this preview?",
            `${application.name} / ${environment.name}\n${kind.branch}\n${detail.operation.id}\nReuse the captured images and secret versions. Volumes stay unchanged. Jobs will not run.`,
            { id, action: { restore: detail.operation.id } },
          );
        }}
      />
    </Section>
  );
}
