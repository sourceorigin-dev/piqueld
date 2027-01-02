import { router, Stack } from "expo-router";
import { useState } from "react";
import { Alert, Keyboard } from "react-native";

import { NEW, Read, Unavailable, useItem } from "@/browse.tsx";
import { useChange } from "@/change.ts";
import { Menu } from "@/filters.tsx";
import { HeaderItems } from "@/header.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { toast } from "@/toast.tsx";
import { Button, Input, Row, Section, Toggle } from "@/ui.tsx";
import {
  changeWebhook,
  destinationDraft,
  destinationRequest,
  destinations,
  kinds,
  webhookAccess,
  type Destination,
} from "@/webhooks.ts";

const examples: Destination[] = [
  {
    name: "on-call",
    created_at_ms: 0,
    updated_at_ms: 0,
    settings: {
      kind: "slack",
      enabled: true,
      applications: { only: ["app-search"] },
      previews: false,
      categories: { deployment_failures: { message: null }, recovery: { message: null } },
    },
  },
  {
    name: "releases",
    configured: true,
    created_at_ms: 0,
    updated_at_ms: 0,
    settings: {
      kind: "discord",
      enabled: true,
      applications: "all",
      previews: true,
      categories: { deployment_succeeded: { message: "Ready to review" } },
    },
  },
];

export default function Webhooks() {
  return <ProfileScreen content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const { item, open } = useItem();
  const access = webhookAccess(profile, profile.origin === undefined);
  if (!access.list || (item === NEW && !access.manage)) return <Unavailable />;
  return (
    <>
      {item === undefined && access.history ? (
        <Section>
          <Row
            title="Delivery history"
            icon="clock.arrow.circlepath"
            onPress={() => {
              router.push({
                pathname: "/profiles/[profile]/deliveries",
                params: { profile: profile.id },
              });
            }}
          />
        </Section>
      ) : null}
      <Read
        profile={profile}
        label="destinations"
        resource="webhooks"
        load={destinations}
        sample={() => examples}
      >
        {(items) => {
          if (item !== undefined) {
            const destination = items.find((row) => row.name === item);
            if (item !== NEW && destination === undefined) return <Unavailable />;
            return (
              <Editor
                key={destination?.updated_at_ms ?? NEW}
                profile={profile}
                items={items}
                destination={destination}
              />
            );
          }
          return (
            <Section
              title="Destinations"
              footer="These webhooks receive events from this installation. They don’t change alerts on your iPhone."
            >
              {items.length === 0 ? <Row title="No webhook destinations" /> : null}
              {items.map(({ name, settings, configured }) => {
                const count = Object.keys(settings.categories).length;
                const apps = settings.applications;
                const scope =
                  apps === "all"
                    ? "Every application"
                    : apps.only.length === 0
                      ? "No applications"
                      : apps.only
                          .map(
                            (id) => profile.applications.find((app) => app.id === id)?.name ?? id,
                          )
                          .join(", ");
                return (
                  <Row
                    key={name}
                    title={name}
                    value={settings.enabled ? "Enabled" : "Disabled"}
                    tone={settings.enabled ? "ok" : "muted"}
                    detail={[
                      `${kinds[settings.kind]}, ${String(count)} ${count === 1 ? "category" : "categories"}`,
                      scope,
                      settings.previews && "Previews",
                      configured === true && "Read-only",
                    ]
                      .filter(Boolean)
                      .join(", ")}
                    onPress={() => {
                      open(name);
                    }}
                  />
                );
              })}
              {access.manage ? (
                <Button
                  title="Add destination"
                  onPress={() => {
                    open(NEW);
                  }}
                />
              ) : null}
            </Section>
          );
        }}
      </Read>
    </>
  );
}

function Editor({
  profile,
  destination,
  items,
}: {
  profile: ViewProfile;
  destination: Destination | undefined;
  items: Destination[];
}) {
  const { confirm, pending, sample } = useChange(profile);
  const [input, setName] = useState(destination?.name ?? "");
  const [url, setUrl] = useState("");
  const [draft, setDraft] = useState(() => destinationDraft(destination?.settings));
  const name = input.trim();
  const editable = webhookAccess(profile, sample).manage && destination?.configured !== true;
  const taken = destination === undefined && items.some((row) => row.name === name);
  const update = (patch: Partial<typeof draft>) => {
    setDraft((current) => ({ ...current, ...patch }));
  };
  const apps = new Map(profile.applications.map(({ id, name }) => [id, name]));
  for (const id of draft.applications) if (!apps.has(id)) apps.set(id, id);
  const slack = draft.kind === "slack";
  type Rule = (typeof draft.rules)[number];
  const changeRule = (rule: Rule, patch: Partial<Rule>) => {
    update({ rules: draft.rules.map((item) => (item === rule ? { ...item, ...patch } : item)) });
  };
  const messages = draft.rules.filter((rule) => rule.checked && (editable || rule.message !== ""));
  function done(message: string) {
    router.back();
    toast(message);
  }
  function save() {
    Keyboard.dismiss();
    if (!/^[a-z](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(name)) {
      Alert.alert(
        "Check the name",
        "Use 1–63 lowercase letters, digits or hyphens. Start with a letter and end with a letter or digit.",
      );
      return;
    }
    try {
      const body = destinationRequest(draft, url);
      const replace =
        destination !== undefined &&
        (body.url !== undefined || draft.kind !== destination.settings.kind);
      confirm(
        `Save ${name}?`,
        replace
          ? "Changing the URL or kind cancels pending deliveries. The new receiver won’t get recoveries for failures sent to the old one."
          : "These settings apply across the installation. Turning off notifications cancels affected pending deliveries.",
        "Save",
        false,
        (client, current, _, signal) =>
          changeWebhook(
            client,
            current,
            {
              type: "save",
              name,
              body,
              previous: destination,
            },
            signal,
          ),
        () => {
          done("Destination saved");
        },
      );
    } catch (error) {
      Alert.alert("Check your messages", error instanceof Error ? error.message : String(error));
    }
  }
  const toggle = (title: string, value: boolean, onChange: (value: boolean) => void) => (
    <Toggle
      key={title}
      title={title}
      value={value}
      onChange={onChange}
      disabled={!editable || pending}
    />
  );
  return (
    <>
      <Stack.Screen options={{ title: destination?.name ?? "Add destination" }} />
      {editable ? (
        <HeaderItems
          items={[
            {
              title: "Save destination",
              icon: "checkmark",
              run: save,
              disabled:
                pending || taken || name === "" || (destination === undefined && url.trim() === ""),
            },
          ]}
        />
      ) : null}
      <Section
        footer={
          taken
            ? "This name is already in use."
            : editable
              ? "piqueld encrypts the URL and never shows it again."
              : destination?.overrides_stored === true
                ? "The configuration file overrides a saved destination."
                : destination?.configured === true
                  ? "The configuration file sets this destination."
                  : "You need notifications:manage to change or test destinations."
        }
      >
        {destination === undefined ? (
          <Input label="Name" value={input} onChangeText={setName} placeholder="on-call" />
        ) : null}
        {editable ? (
          <Menu
            label="Kind"
            choices={Object.values(kinds)}
            value={kinds[draft.kind]}
            onChange={(choice) => {
              update({
                kind: choice === "Slack" ? "slack" : choice === "Discord" ? "discord" : "json",
              });
            }}
          />
        ) : (
          <Row title="Kind" value={kinds[draft.kind]} />
        )}
        {editable ? (
          <Input
            label="Webhook URL"
            secureTextEntry
            textContentType="none"
            value={url}
            onChangeText={setUrl}
            placeholder={destination === undefined ? "https://…" : "Unchanged"}
          />
        ) : null}
        {toggle("Enabled", draft.enabled, (enabled) => {
          update({ enabled });
        })}
      </Section>
      {editable && destination !== undefined ? (
        <Section>
          <Button
            title="Send test"
            disabled={pending}
            onPress={() => {
              confirm(
                `Send a test to ${name}?`,
                "This sends a message to the saved webhook immediately. Tests stay out of delivery history.",
                "Send test",
                false,
                (client, current, _, signal) =>
                  changeWebhook(client, current, { type: "test", destination }, signal),
                "Test acknowledged",
              );
            }}
          />
        </Section>
      ) : null}
      <Section
        title="Applications"
        footer="Every application includes future ones. Server events go to this destination regardless of the applications selected."
      >
        {toggle("Every application", draft.all, (all) => {
          update({ all });
        })}
        {draft.all
          ? null
          : Array.from(apps, ([id, label]) =>
              toggle(label, draft.applications.includes(id), (checked) => {
                update({
                  applications: checked
                    ? [...draft.applications, id]
                    : draft.applications.filter((item) => item !== id),
                });
              }),
            )}
        {toggle("Previews", draft.previews, (previews) => {
          update({ previews });
        })}
      </Section>
      <Section title="Categories" {...(slack ? { footer: "Slack omits custom messages." } : {})}>
        {draft.rules.map((rule) =>
          toggle(rule.label, rule.checked, (checked) => {
            changeRule(rule, { checked });
          }),
        )}
      </Section>
      {slack || messages.length === 0 ? null : (
        <Section
          title="Messages"
          footer="Each message goes with every notification in its category. Discord mentions notify people."
        >
          {messages.map((rule) =>
            editable ? (
              <Input
                key={rule.category}
                label={rule.label}
                value={rule.message}
                placeholder="Optional message"
                onChangeText={(message) => {
                  changeRule(rule, { message });
                }}
              />
            ) : (
              <Row key={rule.category} title={rule.label} detail={rule.message} />
            ),
          )}
        </Section>
      )}
      {editable && destination !== undefined ? (
        <Section>
          <Button
            title="Delete destination"
            destructive
            disabled={pending}
            onPress={() => {
              confirm(
                `Delete ${name}?`,
                "Pending deliveries will be cancelled. Delivery history will keep this name.",
                "Delete",
                true,
                (client, current, _, signal) =>
                  changeWebhook(client, current, { type: "delete", destination }, signal),
                () => {
                  done("Destination deleted");
                },
              );
            }}
          />
        </Section>
      ) : null}
    </>
  );
}
