import { settle, type Schemas } from "@piqueld/client";
import { useState, type ReactNode } from "react";
import { Alert } from "react-native";

import { Read } from "./browse.tsx";
import { Menu } from "./filters.tsx";
import { Editor, Input, readResult, useIntegration, type Connection } from "./integration.tsx";
import { Button, Row, Section } from "./ui.tsx";

type Account = Schemas["DnsProviderAccount"];
const providers = { cloudflare: "Cloudflare", ovh: "OVH" };

function describe(item: Account | Schemas["FileDnsProvider"]) {
  return [
    providers[item.kind],
    item.endpoint,
    item.manage_records ? "Managed records" : "Manual records",
  ]
    .filter(Boolean)
    .join(" • ");
}

export function ProviderList({
  profile,
  children,
}: Connection & { children: (data: Schemas["DnsProviders"]) => ReactNode }) {
  return (
    <Read<Schemas["DnsProviders"]>
      profile={profile}
      sensitive
      resource="dns-accounts"
      label="provider accounts"
      sample={() => ({
        accounts: [
          {
            name: "public-zone",
            kind: "cloudflare",
            created_at_ms: 0,
            updated_at_ms: 0,
            manage_records: true,
          },
        ],
        file: [{ name: "private-zone", kind: "ovh", endpoint: "ovh-eu", manage_records: false }],
      })}
      load={(client, signal) =>
        readResult(settle(client.GET("/api/v1/system/dns/providers", { signal })))
      }
    >
      {children}
    </Read>
  );
}

export function Providers({ profile }: Connection) {
  const { editable } = useIntegration(profile);
  return (
    <ProviderList profile={profile}>
      {({ accounts, file = [] }) => {
        const names = [...accounts, ...file].map((a) => a.name);
        return (
          <Section title="Provider accounts">
            {names.length === 0 && <Row title="No provider accounts" />}
            {file.map((item, i) => (
              <Row
                key={i}
                title={item.name ?? providers[item.kind]}
                value="Configured"
                detail={describe(item)}
              />
            ))}
            {accounts.map((account) => {
              const pinned = file.some((item) => item.name === account.name);
              return (
                <Editor
                  key={account.name + String(account.updated_at_ms)}
                  title={account.name}
                  value={pinned ? "Overridden" : "Saved"}
                  detail={describe(account)}
                >
                  {editable && (
                    <AccountForm
                      profile={profile}
                      account={account}
                      pinned={pinned}
                      names={names}
                    />
                  )}
                </Editor>
              );
            })}
            {editable && (
              <Editor title="Add provider" detail="Cloudflare or OVH">
                <AccountForm profile={profile} names={names} pinned={false} />
              </Editor>
            )}
          </Section>
        );
      }}
    </ProviderList>
  );
}

const regions = ["ovh-eu", "ovh-ca", "ovh-us"] as const;
function AccountForm({
  profile,
  account,
  names,
  pinned,
}: Connection & { account?: Account; names: (string | null | undefined)[]; pinned: boolean }) {
  const { pending, save } = useIntegration(profile);
  const [draft, setName] = useState(account?.name ?? "");
  const [kind, choose] = useState<"Cloudflare" | "OVH">(
    account?.kind === "ovh" ? "OVH" : "Cloudflare",
  );
  const [endpoint, region] = useState<Schemas["OvhEndpoint"]>(account?.endpoint ?? "ovh-eu");
  const [replace, setReplace] = useState(account === undefined);
  const [records, manage] = useState(account?.manage_records === true);
  const [token, setToken] = useState("");
  const [key, setKey] = useState("");
  const [secret, setSecret] = useState("");
  const [consumer, setConsumer] = useState("");
  const name = draft.trim();
  const invalid =
    !/^[a-z](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(name) ||
    (account === undefined && names.includes(name));
  const credentials: Schemas["DnsCredentials"] =
    kind === "Cloudflare"
      ? { kind: "cloudflare", api_token: token.trim() }
      : {
          kind: "ovh",
          endpoint,
          application_key: key.trim(),
          application_secret: secret.trim(),
          consumer_key: consumer.trim(),
        };
  const missing = replace && Object.values(credentials).includes("");
  function clear() {
    setToken("");
    setKey("");
    setSecret("");
    setConsumer("");
  }
  function submit() {
    const body = { manage_records: records, ...(replace ? { credentials } : {}) };
    save(
      "Save " + name + "?",
      kind +
        " • " +
        (records
          ? "Allow piqueld to create, change and delete route records in these zones."
          : "Leave route records under manual control.") +
        (replace ? " New credentials are checked before saving." : " Keep existing credentials."),
      "Save",
      false,
      (client, signal) =>
        settle(
          client.PUT("/api/v1/system/dns/providers/{name}", {
            params: { path: { name } },
            body,
            signal,
          }),
        ),
      () => {
        clear();
        if (account === undefined) {
          setName("");
          manage(false);
        } else setReplace(false);
        Alert.alert("Provider saved");
      },
    );
  }
  return (
    <>
      {!pinned && (
        <>
          {account === undefined ? (
            <Input
              label="Account name"
              value={draft}
              onChangeText={setName}
              placeholder="example-zone"
            />
          ) : (
            <Menu
              label="Credentials"
              choices={["Keep credentials", "Replace"]}
              value={replace ? "Replace" : "Keep credentials"}
              onChange={(choice) => {
                clear();
                setReplace(choice === "Replace");
              }}
            />
          )}
          {account === undefined && invalid && draft !== "" && (
            <Row
              title="Choose an unused name"
              detail="Use up to 63 lowercase letters, digits and internal hyphens. Start with a letter."
            />
          )}
          {replace && (
            <>
              <Menu
                label="Provider"
                choices={["Cloudflare", "OVH"] as const}
                value={kind}
                onChange={(value) => {
                  clear();
                  choose(value);
                }}
              />
              {kind === "Cloudflare" ? (
                <Input label="API token" secureTextEntry value={token} onChangeText={setToken} />
              ) : (
                <>
                  <Menu label="Region" choices={regions} value={endpoint} onChange={region} />
                  <Input
                    label="Application key"
                    secureTextEntry
                    value={key}
                    onChangeText={setKey}
                  />
                  <Input
                    label="Application secret"
                    secureTextEntry
                    value={secret}
                    onChangeText={setSecret}
                  />
                  <Input
                    label="Consumer key"
                    secureTextEntry
                    value={consumer}
                    onChangeText={setConsumer}
                  />
                </>
              )}
            </>
          )}
          <Menu
            label="DNS records"
            choices={["Manual records", "Manage records"]}
            value={records ? "Manage records" : "Manual records"}
            onChange={(choice) => {
              manage(choice === "Manage records");
            }}
          />
          <Button
            primary
            title={replace ? "Verify and save" : "Save record settings"}
            disabled={
              pending || invalid || missing || (!replace && records === account?.manage_records)
            }
            onPress={submit}
          />
        </>
      )}
      {account !== undefined && (
        <Button
          destructive
          title="Delete saved provider"
          disabled={pending}
          onPress={() => {
            save(
              "Delete " + name + "?",
              pinned
                ? "The configured provider stays active."
                : "Existing records stay. Renewals and future DNS changes using this provider may fail.",
              "Delete",
              true,
              (client, signal) =>
                settle(
                  client.DELETE("/api/v1/system/dns/providers/{name}", {
                    params: { path: { name } },
                    signal,
                  }),
                ),
              () => {
                clear();
                Alert.alert("Provider removed");
              },
            );
          }}
        />
      )}
    </>
  );
}
