import { settle, type Schemas } from "@piqueld/client";
import { router, Stack, useLocalSearchParams, usePreventRemove } from "expo-router";
import { useHeaderHeight } from "expo-router/react-navigation";
import { useState, type ReactNode } from "react";
import { Alert, Keyboard, KeyboardAvoidingView, StyleSheet, TextInput } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { Shown, Unavailable, useRead, useSelection } from "@/browse.tsx";
import { useChange } from "@/change.ts";
import { permitted } from "@/commands.ts";
import { manifest, type Document, type Review } from "@/document.ts";
import { HeaderItems } from "@/header.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { failure } from "@/session.ts";
import { mono, usePalette } from "@/theme.ts";
import { toast } from "@/toast.tsx";
import { Button, Row, Screen, Section } from "@/ui.tsx";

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
  return <ProfileScreen bare content={Content} />;
}

const SAVED = "Saved manifest";

/** Edit a manifest’s text, then review what saving it changes. */
function Content({ profile }: { profile: ViewProfile }) {
  const params = useLocalSearchParams<{ application?: string }>();
  const { application } = useSelection(profile);
  const [base] = useState(application);
  const [against, compare] = useState(SAVED);
  const targets =
    application?.environments.filter((env) => !env.delete_intent && env.kind?.type !== "preview") ??
    [];
  const [draft, setDraft] = useState<Document>();
  const [review, setReview] = useState<Review>();
  const { pending, send, sample, confirm } = useChange(profile);
  const palette = usePalette();
  const top = useHeaderHeight();
  const { bottom } = useSafeAreaInsets();
  const allowExit = usePreventRemove(draft !== undefined, ({ repeat }) => {
    Alert.alert("Discard your changes?", undefined, [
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
  if (params.application !== undefined && application === undefined)
    return (
      <Screen>
        <Unavailable />
      </Screen>
    );
  const removed =
    review?.environments.filter((row) => row.change === "delete").map((row) => row.environment) ??
    [];
  function save(doc: Document, remove: string[] = []) {
    const warning =
      remove.length > 0
        ? `Deletes ${remove.join(", ")} with their services, secrets and deployment history. Volumes detach and keep their data. This can’t be undone.`
        : removed.length > 0
          ? `${removed.join(", ")} keeps running without its manifest block.`
          : "";
    confirm(
      doc.base === undefined ? "Create this application?" : `Save ${doc.base.name}?`,
      [
        warning,
        "Nothing deploys now, except that changes to syncing and environments can take effect immediately.",
      ]
        .filter(Boolean)
        .join("\n\n"),
      remove.length > 0 ? "Save and delete" : "Save",
      remove.length > 0,
      (client, current, key, signal) => manifest(client, current, doc, signal, { key, remove }),
      (result) => {
        if (!("generation" in result)) return;
        setDraft(undefined);
        allowExit();
        router.back();
        toast(`Saved revision ${String(result.generation)}. Deploy to apply it.`);
      },
    );
  }
  /** Ask the daemon what saving `doc` changes, compared with what runs in `target`. */
  function check(doc: Document, target: string) {
    Keyboard.dismiss();
    setDraft(doc);
    const environment = targets.find((env) => env.name === target);
    if (sample) {
      compare(target);
      setReview(sampleReview(doc, target));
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
        if (!("fields" in result)) return;
        compare(target);
        setReview({
          ...result,
          baseline:
            environment === undefined
              ? result.baseline
              : `${environment.name}, ${result.baseline.toLowerCase()}`,
        });
      },
    );
  }
  function render(doc: Document) {
    const { text } = doc;
    const title = base?.name ?? "New application";
    if (review !== undefined)
      return (
        <>
          <Stack.Screen options={{ title: "Review changes", headerBackVisible: false }} />
          <HeaderItems
            placement="left"
            items={[
              {
                title: "Edit again",
                icon: "pencil",
                disabled: pending,
                run: () => {
                  setReview(undefined);
                },
              },
            ]}
          />
          <HeaderItems
            items={[
              targets.length === 0
                ? null
                : {
                    title: "Compare with",
                    icon: "arrow.left.arrow.right",
                    items: [SAVED, ...targets.map(({ name }) => name)].map((name) => ({
                      title: name,
                      on: name === against,
                      disabled: pending,
                      run: () => {
                        check(doc, name);
                      },
                    })),
                  },
            ]}
          />
          <Screen>
            <Plan review={review} />
            <Section>
              <Button
                primary
                title={removed.length > 0 ? "Save and keep environments" : "Save"}
                disabled={pending}
                onPress={() => {
                  save(doc);
                }}
              />
            </Section>
            {removed.length > 0 && (sample || permitted(profile, base?.id, "apps:delete")) ? (
              <Section footer={`Deletes ${removed.join(", ")} for good.`}>
                <Button
                  destructive
                  title="Save and delete removed environments"
                  disabled={pending}
                  onPress={() => {
                    save(doc, removed);
                  }}
                />
              </Section>
            ) : null}
          </Screen>
        </>
      );
    return (
      <>
        <Stack.Screen options={{ title, headerBackVisible: true }} />
        <HeaderItems placement="left" items={[]} />
        <HeaderItems
          items={[
            {
              title: "Review changes",
              icon: "checkmark",
              disabled: pending || text.trim() === "",
              run: () => {
                check(doc, SAVED);
              },
            },
          ]}
        />
        <KeyboardAvoidingView
          behavior="padding"
          keyboardVerticalOffset={-bottom}
          style={{
            flex: 1,
            paddingTop: top,
            paddingBottom: bottom,
            backgroundColor: palette.surface,
          }}
        >
          <TextInput
            accessibilityLabel="TOML manifest"
            multiline
            value={text}
            editable={!pending}
            autoCapitalize="none"
            autoCorrect={false}
            spellCheck={false}
            smartInsertDelete={false}
            keyboardType="ascii-capable"
            selectionColor={palette.accent}
            onChangeText={(value) => {
              setDraft({ ...doc, text: value });
            }}
            style={[styles.text, { color: palette.ink }]}
          />
        </KeyboardAvoidingView>
      </>
    );
  }

  if (base === undefined) return render(draft ?? { text: starter });
  return (
    <Saved profile={profile} application={base}>
      {(text) => render(draft ?? { text, base })}
    </Saved>
  );
}

/** Reads an application’s manifest as text. */
function Saved({
  profile,
  application,
  children,
}: {
  profile: ViewProfile;
  application: Schemas["ApplicationSummary"];
  children: (text: string) => ReactNode;
}) {
  const reply = useRead<string>({
    profile,
    resource: `toml/${application.id}/${String(application.generation)}`,
    sample: () => starter.replace('"hello"', JSON.stringify(application.name)),
    load: async (client, signal) => {
      const result = await settle(
        client.GET("/api/v1/applications/{id}/manifest", {
          signal,
          params: { path: { id: application.id } },
          parseAs: "text",
        }),
      );
      if (!result.ok) throw failure(result.failure);
      return result.data;
    },
  });
  if (reply.data !== undefined) return children(reply.data);
  return (
    <Screen>
      <Shown reply={reply} label="manifest">
        {children}
      </Shown>
    </Screen>
  );
}

/** What the sample installation would change, without asking a daemon. */
function sampleReview({ base }: Document, target: string): Review {
  return {
    fields: [{ field: "services.web.replicas", before: "1", after: "2" }],
    environments: [],
    issues: [],
    rollouts: [
      { service: "web", order: "start-first", order_source: "derived", monitor_seconds: 15 },
    ],
    baseline:
      base === undefined
        ? "New application"
        : target === SAVED
          ? SAVED
          : `${target}, last deployment`,
  };
}

const styles = StyleSheet.create({
  text: {
    flex: 1,
    paddingHorizontal: 16,
    paddingVertical: 12,
    fontFamily: mono,
    fontSize: 14,
    lineHeight: 20,
    textAlignVertical: "top",
  },
});

function source(value: Schemas["DeclaredSource"]) {
  switch (value.type) {
    case "saved":
      return "the saved manifest";
    case "branch":
      return [value.branch, value.commit].filter(Boolean).join(" at ");
    case "promoted":
      return "releases of " + value.from;
  }
}
function description(row: Schemas["EnvironmentChange"]) {
  switch (row.change) {
    case "delete":
      return "Its block is gone. Choose whether to keep it when saving.";
    case "undeclared":
      return "Not in the manifest. Keeps running.";
    case "create":
      return `New, from ${source(row.source)}${row.sync ? ", deploys on push" : ""}`;
    case "source":
      return source(row.from) + " → " + source(row.to);
    case "sync":
      return row.sync ? "Starts deploying on push" : "Stops deploying on push";
  }
}
/** What saving changes: problems first, then the changes and how each service rolls out. */
function Plan({ review }: { review: Review }) {
  return (
    <>
      {review.issues.length === 0 ? null : (
        <Section title="Problems">
          {review.issues.map((row, index) => (
            <Row
              key={index}
              tone={row.blocking ? "bad" : "warn"}
              value={row.blocking ? "Blocks deploys" : "Warning"}
              title={row.resource}
              detail={row.message}
            />
          ))}
        </Section>
      )}
      <Section title="Changes" footer={`Compared with: ${review.baseline}.`}>
        {review.fields.length === 0 ? <Row title="None" /> : null}
        {review.fields.map(({ field, before, after }, index) => (
          <Row
            key={index}
            title={field}
            code
            detail={[
              typeof before === "string" ? "− " + before : null,
              typeof after === "string" ? "+ " + after : null,
            ]
              .filter(Boolean)
              .join("\n")}
          />
        ))}
      </Section>
      {review.environments.length === 0 ? null : (
        <Section title="Environments">
          {review.environments.map((row, index) => (
            <Row
              key={index}
              title={row.environment}
              detail={description(row)}
              {...(row.change === "delete" ? { value: "Removed", tone: "warn" as const } : {})}
            />
          ))}
        </Section>
      )}
      {review.rollouts.length === 0 ? null : (
        <Section
          title="On the next deployment"
          {...(review.coverage === "resolution"
            ? { footer: "piqueld still has to look up the images." }
            : {})}
        >
          {review.rollouts.map((row) => (
            <Row
              key={row.service}
              title={row.service}
              detail={`${row.order === "stop-first" ? "Stops the old replica first" : "Starts the new replica first"}, watched for ${String(row.monitor_seconds)}s`}
            />
          ))}
        </Section>
      )}
    </>
  );
}
