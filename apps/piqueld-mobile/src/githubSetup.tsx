import { settle, type Schemas } from "@piqueld/client";
import { requireNativeModule } from "expo";
import { useState } from "react";
import { Alert, Keyboard } from "react-native";

import { useChange } from "./change.ts";
import { permitted } from "./commands.ts";
import { Menu } from "./filters.tsx";
import { Input, readResult, type Connection } from "./integration.tsx";
import { profiles } from "./profileScreen.tsx";
import { Button, Row, Section } from "./ui.tsx";

interface GitHubBrowser {
  prepareGitHub(): Promise<number>;
  openGitHub(
    action: string,
    manifest: string,
    webhook: string | null,
  ): Promise<Schemas["GithubAppCode"] | null>;
  closeGitHub(): Promise<void>;
}

const accounts = ["Personal", "Organization"] as const;
const access = ["Read repositories", "Read and receive pushes"] as const;

export function GitHubSetup({ profile, webhook }: Connection & { webhook: string | null }) {
  const { pending, confirm } = useChange(profile);
  const [account, select] = useState<(typeof accounts)[number]>("Personal");
  const [name, setName] = useState("");
  const [scope, choose] = useState<(typeof access)[number]>(
    webhook === null ? access[0] : access[1],
  );
  const organization = account === "Organization" ? name.trim() : null;
  const push = scope === access[1];
  const invalid =
    organization !== null && !/^[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,37}[a-zA-Z0-9])?$/.test(organization);

  function connect() {
    Keyboard.dismiss();
    confirm<Schemas["GithubApp"] | null>(
      "Create a private GitHub App?",
      [
        organization === null
          ? "Use the personal account signed in on GitHub."
          : "Owner: " + organization,
        push
          ? "Read selected repositories and deliver pushes to " + (webhook ?? "")
          : "Read only the repositories you choose.",
        "Confirm the account and permissions on GitHub.",
      ].join("\n\n"),
      "Continue",
      false,
      async (client, installation, _, signal) => {
        if (!permitted(installation, undefined, "settings:manage"))
          throw new Error("You need settings:manage.");
        if (profile.origin === undefined) throw new Error("Sample only.");
        const browser = requireNativeModule<GitHubBrowser>("PiqueldSources");
        const port = await browser.prepareGitHub();
        try {
          const form = await readResult(
            settle(
              client.POST("/api/v1/github/app/form", {
                body: { loopback_port: port, organization, mode: push ? "push" : "repositories" },
                signal,
              }),
            ),
          );
          signal.throwIfAborted();
          const path = organization === null ? "" : "/organizations/" + organization;
          if (!form.url.startsWith("https://github.com" + path + "/settings/apps/new?state="))
            throw new Error("The GitHub account changed. Start again.");
          const returned = await browser.openGitHub(form.url, form.manifest, push ? webhook : null);
          if (returned === null) return null;
          signal.throwIfAborted();
          return await profiles.change(profile, signal, (fresh, current) => {
            if (!permitted(current, undefined, "settings:manage"))
              throw new Error("You need settings:manage.");
            return readResult(settle(fresh.POST("/api/v1/github/app", { body: returned, signal })));
          });
        } finally {
          await browser.closeGitHub();
        }
      },
      (app) => {
        if (app !== null)
          Alert.alert("Connected " + app.name, "Choose repositories to install the app on GitHub.");
      },
    );
  }
  return (
    <Section
      title="Connect GitHub App"
      footer="GitHub will ask you to confirm the app. You choose which repositories it can read after connecting."
    >
      <Menu label="Owner" choices={accounts} value={account} onChange={select} />
      {organization !== null && (
        <Input
          label="Organization"
          placeholder="GitHub organization name"
          value={name}
          onChangeText={setName}
        />
      )}
      {invalid && name !== "" && (
        <Row
          title="Enter a valid organization name"
          detail="Use up to 39 letters, digits or internal hyphens."
        />
      )}
      {webhook === null ? (
        <Row
          title="Read repositories"
          detail="Set a webhook hostname under Network to receive pushes."
        />
      ) : (
        <Menu label="Access" choices={access} value={scope} onChange={choose} />
      )}
      {push && webhook !== null && <Row title="Push delivery" detail={webhook} />}
      <Button
        primary
        title={pending ? "Connecting…" : "Continue to GitHub"}
        disabled={pending || invalid || (push && webhook === null)}
        onPress={connect}
      />
    </Section>
  );
}
