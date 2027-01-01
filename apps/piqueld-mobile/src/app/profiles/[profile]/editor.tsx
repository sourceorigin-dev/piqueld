import { settle } from "@piqueld/client";
import { router, Stack, usePreventRemove, useLocalSearchParams } from "expo-router";
import { useState } from "react";
import { Alert, Keyboard } from "react-native";

import { Read, Unavailable, useSelection } from "../../../browse.tsx";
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
  function save(doc: Document) {
    Alert.alert(
      doc.base === undefined ? "Create application?" : `Save ${doc.base.name}?`,
      `${identity}\nSave configuration without deploying. Changes to sync and environment settings can take effect immediately.`,
      sample
        ? [{ text: "Done" }]
        : [
            { text: "Cancel", style: "cancel" },
            {
              text: "Save",
              onPress: () => {
                void send(
                  (client, current, key, signal) => manifest(client, current, doc, signal, key),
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
          {review === undefined ? (
            <Button
              primary
              title={pending ? "Checking…" : sample ? "Example review" : "Check manifest"}
              disabled={pending || text.trim() === ""}
              onPress={() => {
                Keyboard.dismiss();
                setDraft(doc);
                if (sample) {
                  setReview({ fields: ["services.web.replicas"], environments: [], issues: [] });
                  return;
                }
                void send(
                  (client, current, _, signal) => manifest(client, current, doc, signal),
                  (result) => {
                    if ("fields" in result) setReview(result);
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
            <Section title="Planned changes">
              <Row
                title="Fields"
                detail={review.fields.length === 0 ? "No field changes" : review.fields.join("\n")}
              />
              {review.environments.length > 0 ? (
                <Row title="Environments" detail={review.environments.join("\n")} />
              ) : null}
              {review.issues.length > 0 ? (
                <Row title="Deployment diagnostics" detail={review.issues.join("\n")} />
              ) : null}
            </Section>
            <Section>
              <Button
                primary
                title="Save without deploying"
                disabled={pending}
                onPress={() => {
                  save(doc);
                }}
              />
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
