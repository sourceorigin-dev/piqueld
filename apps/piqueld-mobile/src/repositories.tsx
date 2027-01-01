import { requireNativeModule } from "expo";
import { router, Stack } from "expo-router";
import { Menu } from "./filters.tsx";
import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Alert, Share } from "react-native";

import { NEW, Read, Unavailable, useItem } from "./browse.tsx";
import { HeaderItems } from "./header.tsx";
import { readResult, useIntegration, type Connection } from "./integration.tsx";
import { toast } from "./toast.tsx";
import { reportFailure, Input, Button, Empty, Row, Section } from "./ui.tsx";

type Repository = Schemas["SshRepositoryView"];

/** The Git repositories read over SSH, or the keys of one of them. */
export function Repositories({ profile }: Connection) {
  const { editable } = useIntegration(profile);
  const { item: selected, open } = useItem();
  return (
    <Read<Repository[]>
      profile={profile}
      resource="ssh-repositories"
      label="SSH repositories"
      sample={() => [
        {
          repository: "git@git.example.com:team/storefront.git",
          public_key: "Sample only, no deploy key",
          source: "changed",
          trust_configured: false,
          host_keys: [{ key: "ssh-ed25519 sample", fingerprint: "Sample fingerprint" }],
        },
      ]}
      load={(client, signal) =>
        readResult(settle(client.GET("/api/v1/system/ssh-repositories", { signal })))
      }
    >
      {(items) => {
        if (selected === NEW)
          return (
            <>
              <Stack.Screen options={{ title: "New repository" }} />
              <Trust profile={profile} />
            </>
          );
        if (selected !== undefined) {
          const item = items.find((row) => row.repository === selected);
          return item === undefined ? <Unavailable /> : <Access item={item} profile={profile} />;
        }
        return (
          <>
            <HeaderItems
              items={[
                editable
                  ? {
                      title: "Add repository",
                      icon: "plus",
                      run: () => {
                        open(NEW);
                      },
                    }
                  : null,
              ]}
            />
            {items.length === 0 ? (
              <Empty
                icon="key"
                title="No SSH repositories"
                detail="Add one to deploy from a private repository outside GitHub, with its own deploy key."
              />
            ) : (
              <Section>
                {items.map(({ repository, source, host_keys }) => (
                  <Row
                    key={repository}
                    title={repository}
                    {...(source === "configured" ? { value: "Host" } : {})}
                    {...(host_keys.length === 0
                      ? { value: "Needs host keys", tone: "warn" as const }
                      : {})}
                    onPress={() => {
                      open(repository);
                    }}
                  />
                ))}
              </Section>
            )}
          </>
        );
      }}
    </Read>
  );
}

function Access({ item, profile }: Connection & { item: Repository }) {
  const { pending, editable, save, check } = useIntegration(profile);
  const [editing, edit] = useState<"deploy" | "server">();
  const pinned = item.source === "configured";
  const { repository } = item;
  const params = { path: { repository } };
  if (editing !== undefined)
    return (
      <Trust
        profile={profile}
        target={repository}
        importOnly={editing === "deploy"}
        close={() => {
          edit(undefined);
        }}
      />
    );
  return (
    <>
      <Stack.Screen options={{ title: "Repository" }} />
      <Section {...(pinned ? { footer: "Set in the host configuration." } : {})}>
        <Row title={repository} icon="chevron.left.forwardslash.chevron.right" />
        {editable && item.host_keys.length > 0 && (
          <Button
            title="Check read access"
            disabled={pending}
            onPress={() => {
              check(
                (client, signal) =>
                  settle(
                    client.POST("/api/v1/system/ssh-repositories/{repository}/check", {
                      params,
                      signal,
                    }),
                  ),
                (readable) => {
                  toast(
                    readable ? "piqueld can read this repository" : "piqueld can’t read it",
                    readable ? "ok" : "bad",
                  );
                },
                true,
              );
            }}
          />
        )}
      </Section>
      <Section
        title="Deploy key"
        footer="Add this public key to the repository on its Git host, with read access."
      >
        <Row title="Public key" code detail={item.public_key} />
        {profile.origin !== undefined && (
          <Button
            title="Share public key"
            onPress={() => {
              Share.share({ message: item.public_key }).catch(reportFailure);
            }}
          />
        )}
        {editable && !pinned && (
          <Button
            title="Replace with a key from Files"
            disabled={pending}
            onPress={() => {
              edit("deploy");
            }}
          />
        )}
      </Section>
      <Section
        title="Server keys"
        footer={
          item.trust_configured
            ? "Set in the host configuration."
            : "Every repository on this host and port trusts these keys."
        }
      >
        {item.host_keys.length === 0 && (
          <Row title="None" value="Needed" tone="warn" detail="Add the server’s published keys." />
        )}
        {item.host_keys.map(({ key, fingerprint }) => (
          <Row key={key} title={key.split(" ")[0] ?? "Host key"} code detail={fingerprint} />
        ))}
        {editable && !pinned && !item.trust_configured && (
          <Button
            title={item.host_keys.length === 0 ? "Add server keys" : "Replace server keys"}
            disabled={pending}
            onPress={() => {
              edit("server");
            }}
          />
        )}
      </Section>
      {editable && (!pinned || item.overrides_stored === true) && (
        <Section>
          <Button
            destructive
            title="Remove saved key"
            disabled={pending}
            onPress={() => {
              save(
                "Remove saved deploy key?",
                `${repository}\n${
                  pinned
                    ? "The configured key stays in use."
                    : "Builds may stop. Removing the last repository also removes saved host trust. Remove the public key from the Git host too."
                }`,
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
                  router.back();
                  toast("Deploy key removed");
                },
              );
            }}
          />
        </Section>
      )}
    </>
  );
}

const keyOptions = ["Generate one", "Choose from Files"] as const;

/** The form that saves a repository’s deploy key, its server’s keys, or both. */
function Trust({
  profile,
  target,
  importOnly = false,
  close,
}: Connection & { target?: string; importOnly?: boolean; close?: () => void }) {
  const [url, setURL] = useState("");
  const [text, setText] = useState("");
  const [mode, select] = useState<(typeof keyOptions)[number]>(keyOptions[0]);
  const [choosing, choose] = useState(false);
  const { pending, save } = useIntegration(
    profile,
    url !== "" || text !== "" || mode !== keyOptions[0],
  );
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
        toast("The sample can’t import a key", "muted");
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
      () => {
        if (close === undefined) router.back();
        else close();
        toast(
          target === undefined && !importing
            ? "Saved. Add its public key to the Git host next."
            : "Repository saved",
        );
      },
    );
  }
  return (
    <>
      <Section
        title={importOnly ? "Replace deploy key" : (target ?? "Repository")}
        {...(importing
          ? {
              footer:
                "Choose an OpenSSH private key without a passphrase, used for nothing else. You review where it goes before it’s sent.",
            }
          : {})}
      >
        {target === undefined && (
          <Input
            label="SSH address"
            value={url}
            onChangeText={setURL}
            placeholder="git@host:team/repo.git"
          />
        )}
        {target === undefined && (
          <Menu label="Deploy key" choices={keyOptions} value={mode} onChange={select} />
        )}
        {importOnly && target !== undefined && <Row title={target} />}
      </Section>
      {!importOnly && (
        <Section
          title="Server keys"
          footer={
            invalid
              ? "Write each key as its type and public data only."
              : replace
                ? "Compare every key with those the server’s owner publishes. Saving changes trust for every repository on this host and port."
                : target === undefined
                  ? "Needed for the first repository on a host. Leave it empty to reuse saved trust."
                  : "Enter every key to trust from now on."
          }
        >
          <Input
            label="Public host keys"
            placeholder="ssh-ed25519 AAAA…"
            multiline
            value={text}
            onChangeText={setText}
          />
        </Section>
      )}
      <Section>
        <Button
          primary
          title={importing ? "Choose deploy key…" : "Save"}
          disabled={disabled}
          onPress={() => {
            review().catch(reportFailure);
          }}
        />
      </Section>
      {close === undefined ? null : (
        <Section>
          <Button title="Cancel" disabled={pending} onPress={close} />
        </Section>
      )}
    </>
  );
}
