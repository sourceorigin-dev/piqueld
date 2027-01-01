import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Alert } from "react-native";

import { Read } from "./browse.tsx";
import { Editor, Input, readResult, useIntegration, type Connection } from "./integration.tsx";
import { Button, Row, Section } from "./ui.tsx";

export function Certificates({ profile }: Connection) {
  return (
    <Read<Schemas["AcmeAccount"]>
      profile={profile}
      sensitive
      resource="acme"
      label="certificate authority"
      sample={() => ({
        directory: "https://acme-v02.api.letsencrypt.org/directory",
        directory_source: "default",
        email: "ops@example.com",
        email_source: "changed",
        certificates: 3,
        failing: 0,
      })}
      load={(client, signal) => readResult(settle(client.GET("/api/v1/system/acme", { signal })))}
    >
      {(data) => (
        <Section title="Certificate authority">
          <Editor
            title="DNS-01 certificates"
            detail={data.directory}
            value={String(data.certificates) + " total"}
          >
            <Account
              profile={profile}
              data={data}
              key={JSON.stringify([
                data.directory,
                data.email,
                data.directory_source,
                data.email_source,
              ])}
            />
          </Editor>
          {data.failing > 0 && (
            <Row title="Failed orders or renewals" tone="bad" value={String(data.failing)} />
          )}
        </Section>
      )}
    </Read>
  );
}

function Account({ profile, data }: Connection & { data: Schemas["AcmeAccount"] }) {
  const { pending, editable, save } = useIntegration(profile);
  const [url, setURL] = useState(data.directory_source === "default" ? "" : data.directory);
  const [contact, setContact] = useState(data.email ?? "");
  const directory = url.trim();
  const email = contact.trim();
  const editDirectory = editable && data.directory_source !== "configured";
  const editEmail = editable && data.email_source !== "configured";
  const changeDirectory =
    editDirectory && directory !== (data.directory_source === "default" ? "" : data.directory);
  const changeEmail = editEmail && email !== (data.email ?? "");
  const reset =
    data.directory_source === "changed" ||
    data.email_source === "changed" ||
    (data.overridden !== undefined && data.overridden !== null);
  const effect =
    "Existing certificates stay in use. Opening an account accepts the authority’s terms. New orders and renewals use this account.";
  return (
    <>
      {editDirectory ? (
        <Input
          label="ACME directory URL"
          placeholder="Let’s Encrypt (default)"
          keyboardType="url"
          value={url}
          onChangeText={setURL}
        />
      ) : (
        <Row title="Directory" value={data.directory_source} detail={data.directory} />
      )}
      {editEmail ? (
        <Input
          label="Contact email"
          placeholder="Optional"
          keyboardType="email-address"
          value={contact}
          onChangeText={setContact}
        />
      ) : (
        <Row title="Contact email" value={data.email_source} detail={data.email ?? "None"} />
      )}
      {data.overridden !== undefined && data.overridden !== null && (
        <Row
          title="Overridden settings"
          detail={[data.overridden.directory, data.overridden.email].filter(Boolean).join("\n")}
        />
      )}
      {(editDirectory || editEmail) && (
        <Button
          primary
          title="Save account"
          disabled={
            pending ||
            !(changeDirectory || changeEmail) ||
            (editDirectory && directory !== "" && !directory.startsWith("https://"))
          }
          onPress={() => {
            const body = {
              ...(editDirectory && directory !== "" ? { directory } : {}),
              ...(editEmail && email !== "" ? { email } : {}),
            };
            save(
              "Change certificate account?",
              [
                directory === "" ? "Let’s Encrypt" : directory,
                email === "" ? "No contact email" : email,
                effect,
              ].join("\n"),
              "Save",
              false,
              (client, signal) => settle(client.PUT("/api/v1/system/acme", { signal, body })),
              () => {
                Alert.alert("Certificate account saved");
              },
            );
          }}
        />
      )}
      {editable && reset && (
        <Button
          destructive
          title="Reset saved account"
          disabled={pending}
          onPress={() => {
            save(
              "Reset certificate account?",
              "Forget saved fields, including any overridden by the host. Configuration and defaults apply. " +
                effect,
              "Reset",
              true,
              (client, signal) => settle(client.DELETE("/api/v1/system/acme", { signal })),
              () => {
                Alert.alert("Saved account reset");
              },
            );
          }}
        />
      )}
    </>
  );
}
