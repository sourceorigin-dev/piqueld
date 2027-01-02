import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";

import { Read } from "./browse.tsx";
import { readResult, SystemStatus, useIntegration, type Connection } from "./integration.tsx";
import { dateTime } from "./time.ts";
import { Input, Button, Empty, Row, Section } from "./ui.tsx";

/** The certificates piqueld holds, and the authority that issues them. */
export function Certificates({ profile }: Connection) {
  return (
    <>
      <SystemStatus profile={profile} label="certificates">
        {({ dns }) =>
          dns === undefined || dns.certificates.length === 0 ? (
            <Empty
              icon="lock.shield"
              title="No certificates yet"
              detail="Certificates proven through DNS appear here once a route needs one."
            />
          ) : (
            <Section title="Issued">
              {dns.certificates.map(({ name, hostnames, error, expires_at_ms: expires }) => {
                const failed = typeof error === "string";
                const expired = typeof expires === "number" && expires < Date.now();
                return (
                  <Row
                    key={name}
                    title={hostnames.join("\n")}
                    value={failed ? "Failed" : expired ? "Expired" : "Valid"}
                    tone={failed || expired ? "bad" : "ok"}
                    detail={
                      error ??
                      (typeof expires === "number" ? `Until ${dateTime(expires)}` : "No expiry")
                    }
                  />
                );
              })}
            </Section>
          )
        }
      </SystemStatus>
      <Read<Schemas["AcmeAccount"]>
        profile={profile}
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
        )}
      </Read>
    </>
  );
}

function Account({ profile, data }: Connection & { data: Schemas["AcmeAccount"] }) {
  const saved = {
    directory: data.directory_source === "default" ? "" : data.directory,
    email: data.email ?? "",
  };
  const [url, setURL] = useState(saved.directory);
  const [contact, setContact] = useState(saved.email);
  const { pending, editable, save } = useIntegration(
    profile,
    url !== saved.directory || contact !== saved.email,
  );
  const directory = url.trim();
  const email = contact.trim();
  const editDirectory = editable && data.directory_source !== "configured";
  const editEmail = editable && data.email_source !== "configured";
  const changed =
    (editDirectory && directory !== saved.directory) || (editEmail && email !== saved.email);
  const insecure = editDirectory && directory !== "" && !directory.startsWith("https://");
  const overridden = data.overridden ?? undefined;
  const effect =
    "Existing certificates stay in use. Opening an account accepts the authority’s terms. New orders and renewals use this account.";
  return (
    <>
      <Section
        title="Certificate authority"
        footer={
          insecure
            ? "The directory must be an HTTPS address."
            : "New certificates and renewals use this account."
        }
      >
        {data.failing > 0 && (
          <Row title="Failed orders or renewals" tone="bad" value={String(data.failing)} />
        )}
        {editDirectory ? (
          <Input
            label="ACME directory"
            placeholder="Let’s Encrypt"
            keyboardType="url"
            value={url}
            onChangeText={setURL}
          />
        ) : (
          <Row title="ACME directory" detail={data.directory} />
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
          <Row title="Contact email" value={data.email ?? "None"} />
        )}
        {overridden !== undefined && (
          <Row
            title="Overridden by the host"
            detail={[overridden.directory, overridden.email].filter(Boolean).join("\n")}
          />
        )}
      </Section>
      {changed && (
        <Section>
          <Button
            primary
            title="Save account"
            disabled={pending || insecure}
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
                "Certificate account saved",
              );
            }}
          />
        </Section>
      )}
      {editable &&
        (data.directory_source === "changed" ||
          data.email_source === "changed" ||
          overridden !== undefined) && (
          <Section>
            <Button
              destructive
              title="Reset saved account"
              disabled={pending}
              onPress={() => {
                save(
                  "Reset certificate account?",
                  `Forget saved fields, including any overridden by the host. Configuration and defaults apply. ${effect}`,
                  "Reset",
                  true,
                  (client, signal) => settle(client.DELETE("/api/v1/system/acme", { signal })),
                  "Certificate account reset",
                );
              }}
            />
          </Section>
        )}
    </>
  );
}
