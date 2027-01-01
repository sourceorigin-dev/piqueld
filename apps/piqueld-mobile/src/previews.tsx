import type { Schemas } from "@piqueld/client";
import { router } from "expo-router";
import { useState } from "react";
import { Keyboard } from "react-native";

import { deploymentLink, Unavailable } from "./browse.tsx";
import { useChange } from "./change.ts";
import { permitted, type Target } from "./commands.ts";
import type { Detail } from "./deployments.ts";
import { HeaderItems, type Action } from "./header.tsx";
import { type ViewProfile } from "./profileScreen.tsx";
import { changePreview, deletingPreview, type Change } from "./preview.ts";
import { toast } from "./toast.tsx";
import { Input, Button, Section, plural } from "./ui.tsx";

function usePreview(profile: ViewProfile, application: string, changed = false) {
  const { confirm: ask, sample, pending } = useChange(profile, changed);
  const deploy = sample || permitted(profile, application, "previews:deploy");
  const remove = sample || permitted(profile, application, "previews:delete");
  function confirm(title: string, message: string, action: Change) {
    const deleting = deletingPreview(action);
    const warning = deleting
      ? "This permanently removes services, secrets and all preview volumes."
      : "A deployment can run code from the repository with access to preview secrets.";
    ask(
      title,
      `${message}\n\n${warning}`,
      deleting ? "Delete" : "Confirm",
      deleting,
      (client, current, key, signal) =>
        changePreview(client, current, application, action, key, signal),
      (result) => {
        if ("count" in result) toast(`Deleting ${plural(result.count, "preview")}`);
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
            title={`Delete ${plural(gone.length, "stale preview")}`}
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
  const [branch, setBranch] = useState("");
  const [slot, setSlot] = useState("");
  const { deploy, pending, confirm } = usePreview(
    profile,
    application.id,
    branch !== "" || slot !== "",
  );
  const chosen = { branch: branch.trim(), slot: slot.trim() };
  if (!deploy) return <Unavailable />;
  return (
    <>
      <Section footer="Use a branch that is pushed. A slot gives the same branch another, separate preview.">
        <Input label="Branch" value={branch} onChangeText={setBranch} />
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
