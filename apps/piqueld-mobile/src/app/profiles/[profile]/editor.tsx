import { settle, type Schemas } from "@piqueld/client";
import { router, Stack, usePreventRemove, useLocalSearchParams } from "expo-router";
import { useState } from "react";
import { Alert, Keyboard } from "react-native";

import { Read, Unavailable, useSelection } from "../../../browse.tsx";
import { Menu } from "../../../filters.tsx";
import { permitted } from "../../../commands.ts";
import { useChange } from "../../../change.ts";
import { manifest, type Document, type Review } from "../../../document.ts";
import { ProfileScreen, type ViewProfile } from "../../../profileScreen.tsx";
import { failure } from "../../../session.ts";
import { usePalette } from "../../../theme.ts";
import { Button, Field, Row, Section } from "../../../ui.tsx";

const starter = `api_version = "piqueld.dev/v1alpha1"
kind = "Application"

[metadata]
name = "hello"

[[spec.services]]
name = "web"
replicas = 1

[spec.services.source]
type = "image"
image = "nginx:alpine"`;

export default function Editor() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const params = useLocalSearchParams<{ application?: string }>();
  const { application } = useSelection(profile);
  const [against, compare] = useState("Saved manifest");
  const targets =
    application?.environments.filter((env) => !env.delete_intent && env.kind?.type !== "preview") ??
    [];
  const environment = targets.find((env) => env.name === against);
  const [draft, setDraft] = useState<Document>();
  const [review, setReview] = useState<Review>();
  const { pending, identity, send, sample } = useChange(profile);
  const palette = usePalette();
  const allowExit = usePreventRemove(draft !== undefined, ({ repeat }) => {
    Alert.alert("Discard this draft?", "Unsaved edits will be lost.", [
      { text: "Keep editing", style: "cancel" },
      {
        text: "Discard",
        style: "destructive",
        onPress: () => {
          setDraft(undefined);
          repeat();
        },
      },
    ]);
  });
  if (params.application !== undefined && application === undefined) return <Unavailable />;
  const removed =
    review?.environments.filter((row) => row.change === "delete").map((row) => row.environment) ??
    [];
  function save(doc: Document, remove: string[] = []) {
    const warning =
      remove.length > 0
        ? `\nDelete ${remove.join(", ")} with all services, secrets and deployment history. Volumes detach and keep their data. This can’t be undone.`
        : removed.length > 0
          ? `\nKeep ${removed.join(", ")} running without their manifest blocks.`
          : "";
    Alert.alert(
      doc.base === undefined ? "Create application?" : `Save ${doc.base.name}?`,
      `${identity}\nSave configuration without deploying. Changes to sync and environment settings can take effect immediately.${warning}`,
      sample
        ? [{ text: "Done" }]
        : [
            { text: "Cancel", style: "cancel" },
            {
              text: remove.length > 0 ? "Save and delete" : "Save",
              style: remove.length > 0 ? "destructive" : "default",
              onPress: () => {
                void send(
                  (client, current, key, signal) =>
                    manifest(client, current, doc, signal, { key, remove }),
                  (result) => {
                    if ("generation" in result) {
                      setDraft(undefined);
                      allowExit();
                      router.back();
                      Alert.alert(
                        `Revision ${String(result.generation)} saved`,
                        "Check your environments before deploying.",
                      );
                    }
                  },
                );
              },
            },
          ],
    );
  }
  function render(doc: Document) {
    const { base, text } = doc;
    return (
      <>
        <Stack.Screen options={{ title: base === undefined ? "New application" : base.name }} />
        <Section
          title={review === undefined ? "Manifest" : "Review changes"}
          footer={
            sample
              ? "Sample only. The daemon validates real manifests."
              : "Drafts stay in memory while this screen is open. Keep secret values out of the manifest."
          }
        >
          <Row
            icon="doc.text"
            title="piqueld.toml"
            value={base === undefined ? "New" : `Revision ${String(base.generation)}`}
          />
          {review === undefined ? (
            <Field
              label="TOML manifest"
              value={text}
              editable={!pending}
              onChangeText={(value) => {
                setDraft({ ...doc, text: value });
              }}
              autoCapitalize="none"
              autoCorrect={false}
              spellCheck={false}
              multiline
              style={{
                height: 350,
                padding: 14,
                color: palette.ink,
                fontFamily: "Menlo",
                fontSize: 14,
                textAlignVertical: "top",
              }}
            />
          ) : null}
          {review === undefined && targets.length > 1 ? (
            <Menu
              label="Compare with"
              choices={["Saved manifest", ...targets.map((env) => env.name)]}
              value={against}
              onChange={compare}
            />
          ) : null}
          {review === undefined ? (
            <Button
              primary
              title={pending ? "Checking…" : sample ? "Example review" : "Check manifest"}
              disabled={pending || text.trim() === ""}
              onPress={() => {
                Keyboard.dismiss();
                setDraft(doc);
                if (sample) {
                  setReview({
                    fields: [{ field: "services.web.replicas", before: "1", after: "2" }],
                    environments: [],
                    issues: [],
                    rollouts: [
                      {
                        service: "web",
                        order: "start-first",
                        order_source: "derived",
                        monitor_seconds: 15,
                      },
                    ],
                    baseline:
                      base === undefined
                        ? "New application"
                        : environment === undefined
                          ? "Saved manifest"
                          : "Last deployment • Revision 4",
                  });
                  return;
                }
                void send(
                  (client, current, _, signal) =>
                    manifest(
                      client,
                      current,
                      doc,
                      signal,
                      environment === undefined ? {} : { environment: environment.id },
                    ),
                  (result) => {
                    if ("fields" in result)
                      setReview({
                        ...result,
                        baseline:
                          environment === undefined
                            ? result.baseline
                            : environment.name + " • " + result.baseline,
                      });
                  },
                );
              }}
            />
          ) : (
            <Button
              title="Continue editing"
              disabled={pending}
              onPress={() => {
                setReview(undefined);
              }}
            />
          )}
        </Section>
        {review === undefined ? null : (
          <>
            <Plan review={review} />
            <Section>
              <Button
                primary
                title={removed.length > 0 ? "Save and keep environments" : "Save without deploying"}
                disabled={pending}
                onPress={() => {
                  save(doc);
                }}
              />
              {removed.length > 0 && (sample || permitted(profile, base?.id, "apps:delete")) ? (
                <Button
                  destructive
                  title="Save and delete removed environments"
                  disabled={pending}
                  onPress={() => {
                    save(doc, removed);
                  }}
                />
              ) : null}
            </Section>
          </>
        )}
      </>
    );
  }

  if (application === undefined) return render(draft ?? { text: starter });
  return (
    <Read<string>
      profile={profile}
      sensitive
      label="manifest"
      resource={`toml/${application.id}/${String(application.generation)}`}
      sample={() => starter.replace('"hello"', JSON.stringify(application.name))}
      load={async (client, signal) => {
        const result = await settle(
          client.GET("/api/v1/applications/{id}/manifest", {
            signal,
            params: { path: { id: application.id } },
            parseAs: "text",
          }),
        );
        if (!result.ok) throw failure(result.failure);
        return result.data;
      }}
    >
      {(text) => render(draft ?? { text, base: application })}
    </Read>
  );
}

function source(value: Schemas["DeclaredSource"]) {
  switch (value.type) {
    case "saved":
      return "Saved manifest";
    case "branch":
      return [value.branch, value.commit].filter(Boolean).join(" • ");
    case "promoted":
      return "Promote from " + value.from;
  }
}
function description(row: Schemas["EnvironmentChange"]) {
  switch (row.change) {
    case "delete":
      return "Block removed. Choose whether to keep this environment when saving.";
    case "undeclared":
      return "Outside the manifest. Keeps running.";
    case "create":
      return `Create • ${source(row.source)} • Sync ${row.sync ? "on" : "off"}`;
    case "source":
      return source(row.from) + " → " + source(row.to);
    case "sync":
      return row.sync ? "Enable sync" : "Disable sync";
  }
}
function Plan({ review }: { review: Review }) {
  return (
    <>
      {review.issues.length === 0 ? null : (
        <Section title="Deployment diagnostics">
          {review.issues.map((row, index) => (
            <Row
              key={index}
              tone={row.blocking ? "bad" : "pending"}
              value={row.blocking ? "Blocking" : row.severity}
              title={row.resource}
              detail={row.message}
            />
          ))}
        </Section>
      )}
      {review.environments.length === 0 ? null : (
        <Section title="Environments">
          {review.environments.map((row, index) => (
            <Row key={index} title={row.environment} detail={description(row)} />
          ))}
        </Section>
      )}
      <Section title="Planned changes">
        <Row title="Compare with" detail={review.baseline} />
        {review.fields.length === 0 ? (
          <Row title="No field changes" />
        ) : (
          review.fields.map(({ field, before, after }, index) => (
            <Row
              key={index}
              title={field}
              detail={[
                typeof before === "string" ? "− " + before : null,
                typeof after === "string" ? "+ " + after : null,
              ]
                .filter(Boolean)
                .join("\n")}
            />
          ))
        )}
      </Section>
      {review.rollouts.length === 0 ? null : (
        <Section
          title="Rollout on deployment"
          footer={
            review.coverage === "resolution"
              ? "Image resolution is still required."
              : "Saving does not deploy."
          }
        >
          {review.rollouts.map((row) => (
            <Row
              key={row.service}
              title={row.service}
              detail={row.order.replaceAll("-", " ")}
              value={`${String(row.monitor_seconds)}s monitor`}
            />
          ))}
        </Section>
      )}
    </>
  );
}
