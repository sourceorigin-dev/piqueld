import { requireNativeModule } from "expo";
import { Menu } from "./filters.tsx";
import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Alert, Text } from "react-native";

import { Read } from "./browse.tsx";
import { Editor, Input, readResult, useIntegration, type Connection } from "./integration.tsx";
import { usePalette } from "./theme.ts";
import { Button, Row, Section } from "./ui.tsx";

type Repository = Schemas["SshRepositoryView"];

export function Repositories({ profile }: Connection) {
  const { editable } = useIntegration(profile);
  return (
    <Read<Repository[]>
      profile={profile}
      sensitive
      resource="ssh-repositories"
      label="SSH repositories"
      sample={() => [
        {
          repository: "git@git.example.com:team/storefront.git",
          public_key: "Sample only · No deploy key",
          source: "changed",
          trust_configured: false,
          host_keys: [{ key: "Sample server key", fingerprint: "Sample fingerprint" }],
        },
      ]}
      load={(client, signal) =>
        readResult(settle(client.GET("/api/v1/system/ssh-repositories", { signal })))
      }
    >
      {(items) => (
        <Section title="SSH repositories">
          {items.length === 0 && <Row title="No saved repositories" />}
          {items.map((item) => (
            <Editor
              key={item.repository}
              title={item.repository}
              value={item.source === "configured" ? "Pinned" : "Saved"}
              detail={
                item.host_keys.length === 0
                  ? "Host keys needed"
                  : item.trust_configured
                    ? "Host keys pinned"
                    : "Host keys saved"
              }
            >
              <Access item={item} profile={profile} />
            </Editor>
          ))}
          {editable && (
            <Editor title="Add repository" detail="Generate a deploy key or choose one from Files.">
              <Trust profile={profile} />
            </Editor>
          )}
        </Section>
      )}
    </Read>
  );
}

function Access({ item, profile }: Connection & { item: Repository }) {
  const palette = usePalette();
  const { pending, editable, save } = useIntegration(profile);
  const pinned = item.source === "configured";
  const { repository } = item;
  const params = { path: { repository } };
  return (
    <>
      <Row
        title="Public deploy key"
        detail="Select to copy. Grant this key read access on the Git host."
      />
      <Text
        selectable
        style={{
          fontFamily: "Menlo",
          fontSize: 13,
          color: palette.ink,
          marginHorizontal: 16,
          marginBottom: 12,
        }}
      >
        {item.public_key}
      </Text>
      {item.host_keys.map(({ key, fingerprint }) => (
        <Row key={key} title={key.split(" ")[0] ?? "Host key"} detail={fingerprint} />
      ))}
      {editable && (
        <>
          {item.host_keys.length > 0 && (
            <Button
              title="Check read access"
              disabled={pending}
              onPress={() => {
                save(
                  "Check repository access?",
                  repository + "\nAsk the daemon to verify it can read this repository.",
                  "Check",
                  false,
                  (client, signal) =>
                    settle(
                      client.POST("/api/v1/system/ssh-repositories/{repository}/check", {
                        params,
                        signal,
                      }),
                    ),
                  (ok) => {
                    Alert.alert(ok ? "Repository readable" : "Read check failed");
                  },
                );
              }}
            />
          )}
          {!pinned && (
            <Editor title="Replace deploy key" detail="Choose a new private key from Files.">
              <Trust profile={profile} target={repository} importOnly />
            </Editor>
          )}
          {!pinned && !item.trust_configured && (
            <Editor
              title="Update server keys"
              detail="Shared by repositories on this host and port."
            >
              <Trust profile={profile} target={repository} />
            </Editor>
          )}
          {(!pinned || item.overrides_stored === true) && (
            <Button
              destructive
              title="Remove saved key"
              disabled={pending}
              onPress={() => {
                save(
                  "Remove saved deploy key?",
                  repository +
                    "\n" +
                    (pinned
                      ? "The configured key stays in use."
                      : "Builds may stop. Removing the last repository also removes saved host trust. Remove the public key from the Git host too."),
                  "Remove",
                  true,
                  (client, signal) =>
                    settle(
                      client.DELETE("/api/v1/system/ssh-repositories/{repository}", {
                        params,
                        signal,
                      }),
                    ),
                  () => {
                    Alert.alert("Saved deploy key removed");
                  },
                );
              }}
            />
          )}
        </>
      )}
    </>
  );
}

const keyOptions = ["Generate or keep", "Import from Files"] as const;

function Trust({
  profile,
  target,
  importOnly = false,
}: Connection & { target?: string; importOnly?: boolean }) {
  const { pending, save } = useIntegration(profile);
  const [url, setURL] = useState("");
  const [text, setText] = useState("");
  const [mode, select] = useState<(typeof keyOptions)[number]>(keyOptions[0]);
  const [choosing, choose] = useState(false);
  const importing = importOnly || mode === keyOptions[1];
  const repository = target ?? url.trim();
  const keys = text
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
  const replace = keys.length > 0;
  const invalid = keys.some((key) => !/^(ssh-|ecdsa-|sk-)[\w@.-]+\s+[A-Za-z0-9+/]+=*$/.test(key));
  const disabled =
    pending ||
    choosing ||
    repository === "" ||
    invalid ||
    (!replace && target !== undefined && !importOnly);
  async function review() {
    let key: string | null = null;
    if (importing) {
      if (profile.origin === undefined) {
        Alert.alert("Sample only", "Use a signed-in profile to choose a file.");
        return;
      }
      choose(true);
      try {
        key = await requireNativeModule<{ chooseDeployKey: () => Promise<string | null> }>(
          "PiqueldSources",
        ).chooseDeployKey();
        if (key === null) return;
      } catch {
        Alert.alert(
          "Couldn’t open deploy key",
          "Choose a readable OpenSSH private key without a passphrase.",
        );
        return;
      } finally {
        choose(false);
      }
    }
    const body: Schemas["SshRepositoryRequest"] = {
      ...(replace ? { host_keys: keys } : {}),
      ...(key === null ? {} : { private_key: key }),
    };
    save(
      importing
        ? "Import private deploy key?"
        : replace
          ? "Trust the verified server keys?"
          : "Save SSH repository?",
      [
        repository,
        replace
          ? "Confirm you verified these keys. This replaces shared host trust."
          : "Reuse saved host trust.",
        importing
          ? "Send the selected private key to this daemon. It replaces any saved deploy key for this repository."
          : "Existing deploy keys are kept. New keys need read access on the Git host.",
      ].join("\n\n"),
      importing ? "Import" : replace ? "Trust and save" : "Save",
      replace || importing,
      (client, signal) =>
        settle(
          client.PUT("/api/v1/system/ssh-repositories/{repository}", {
            params: { path: { repository } },
            signal,
            body,
          }),
        ),
      (item) => {
        setText("");
        setURL("");
        select(keyOptions[0]);
        Alert.alert(
          "Repository saved",
          item.repository + "\nOpen the repository to copy its public key and check access.",
        );
      },
    );
  }
  return (
    <>
      {target === undefined && (
        <Input
          label="SSH repository"
          value={url}
          onChangeText={setURL}
          placeholder="git@host:team/repo.git"
        />
      )}
      {target === undefined && (
        <Menu label="Deploy key" choices={keyOptions} value={mode} onChange={select} />
      )}
      {importing && (
        <Row
          title="OpenSSH private key"
          detail="Choose a dedicated deploy key without a passphrase. You’ll review the destination before sending it."
        />
      )}
      {!importOnly && (
        <>
          <Input
            label="Verified host keys"
            placeholder="One public host key per line"
            multiline
            value={text}
            onChangeText={setText}
          />
          {invalid ? (
            <Row title="Use key type and public data only" tone="warn" />
          ) : (
            <Row
              title={
                replace
                  ? "Verify the server keys"
                  : target === undefined
                    ? "Reuse existing host trust"
                    : "Enter replacement keys"
              }
              detail={
                replace
                  ? "Compare every key with keys published by the server owner. Saving changes trust for every repository on this host and port."
                  : "Use verified server keys for the first repository on a host."
              }
            />
          )}
        </>
      )}
      <Button
        primary
        title={
          importing
            ? "Choose deploy key…"
            : target === undefined
              ? "Save repository"
              : "Save server keys"
        }
        disabled={disabled}
        onPress={() => {
          void review();
        }}
      />
    </>
  );
}
