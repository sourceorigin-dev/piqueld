import { settle, type Schemas } from "@piqueld/client";
import { router, Stack } from "expo-router";
import { useState, type ReactNode } from "react";

import { NEW, Read, Unavailable, useItem } from "./browse.tsx";
import { useChange } from "./change.ts";
import { permitted } from "./commands.ts";
import { Menu } from "./filters.tsx";
import { HeaderItems } from "./header.tsx";
import { readResult, SystemStatus, useIntegration, type Connection } from "./integration.tsx";
import { refresh } from "./profileScreen.tsx";
import { toast } from "./toast.tsx";
import { Input, Button, Empty, Row, Section, Toggle, plural } from "./ui.tsx";

type Account = Schemas["DnsProviderAccount"];
const providers = { cloudflare: "Cloudflare", ovh: "OVH" };

function describe(item: Account | Schemas["FileDnsProvider"]) {
  return [
    [providers[item.kind], item.endpoint].filter(Boolean).join(" "),
    item.manage_records ? "manages records" : "records are manual",
  ].join(", ");
}

/** Reads the accounts at DNS providers, both saved and from the host configuration. */
export function ProviderList({
  profile,
  children,
}: Connection & { children: (data: Schemas["DnsProviders"]) => ReactNode }) {
  return (
    <Read<Schemas["DnsProviders"]>
      profile={profile}
      resource="dns-accounts"
      label="DNS providers"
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

/** The accounts that prove domains and manage records, or the form for one of them. */
export function Providers({ profile }: Connection) {
  const { item } = useItem();
  return (
    <ProviderList profile={profile}>
      {(data) =>
        item === undefined ? (
          <Accounts profile={profile} {...data} />
        ) : (
          <Provider profile={profile} item={item} {...data} />
        )
      }
    </ProviderList>
  );
}

function Accounts({ profile, accounts, file = [] }: Connection & Schemas["DnsProviders"]) {
  const { open } = useItem();
  const { editable } = useIntegration(profile);
  const { pending, send, sample } = useChange(profile);
  const operate = sample || permitted(profile, undefined, "system:operate");
  const empty = accounts.length + file.length === 0;
  /** Ask each provider again whether its credentials work. */
  function check() {
    void send(
      async (client, current, _, signal) => {
        if (!permitted(current, undefined, "system:operate"))
          throw new Error("You need system:operate.");
        const { providers: checked } = await readResult(
          settle(client.POST("/api/v1/system/dns/refresh", { signal })),
        );
        await refresh(profile.id);
        return checked.filter((row) => !row.healthy).length;
      },
      (failed) => {
        if (failed === 0) toast("Every provider is healthy");
        else toast(`${plural(failed, "provider")} failed`, "bad");
      },
      () => 0,
    );
  }
  return (
    <>
      <HeaderItems
        items={[
          operate && !empty
            ? { title: "Check providers", icon: "arrow.clockwise", disabled: pending, run: check }
            : null,
          editable
            ? {
                title: "Add provider",
                icon: "plus",
                run: () => {
                  open(NEW);
                },
              }
            : null,
        ]}
      />
      {empty ? (
        <Empty
          icon="globe"
          title="No DNS providers"
          detail="Add a Cloudflare or OVH account to prove domains and manage their records."
        />
      ) : (
        <Section>
          {file.map((row, index) => (
            <Row
              key={index}
              title={row.name ?? providers[row.kind]}
              value="Host"
              detail={describe(row)}
            />
          ))}
          {accounts.map((row) => (
            <Row
              key={row.name}
              title={row.name}
              {...(file.some(({ name }) => name === row.name) ? { value: "Overridden" } : {})}
              detail={describe(row)}
              onPress={() => {
                open(row.name);
              }}
            />
          ))}
        </Section>
      )}
      {empty ? null : (
        <SystemStatus profile={profile} label="provider checks">
          {({ dns }) =>
            dns === undefined ? null : (
              <Section title="Last check">
                {dns.providers.map((row, index) => (
                  <Row
                    key={index}
                    title={row.name ?? row.kind}
                    value={row.healthy ? "Healthy" : "Failed"}
                    tone={row.healthy ? "ok" : "bad"}
                    detail={[row.zones.join(", "), row.message].filter(Boolean).join("\n")}
                  />
                ))}
              </Section>
            )
          }
        </SystemStatus>
      )}
    </>
  );
}

const regions = ["ovh-eu", "ovh-ca", "ovh-us"] as const;
const blank = { token: "", key: "", secret: "", consumer: "" };

/** One saved account, or the form for a new one. */
function Provider({
  profile,
  item,
  accounts,
  file = [],
}: Connection & Schemas["DnsProviders"] & { item: string }) {
  const account = accounts.find((row) => row.name === item);
  const [draft, setName] = useState(account?.name ?? "");
  const [kind, choose] = useState<"Cloudflare" | "OVH">(
    account?.kind === "ovh" ? "OVH" : "Cloudflare",
  );
  const [endpoint, region] = useState<Schemas["OvhEndpoint"]>(account?.endpoint ?? "ovh-eu");
  const [replace, setReplace] = useState(account === undefined);
  const [records, manage] = useState(account?.manage_records === true);
  const [values, setValues] = useState(blank);
  const changed =
    account === undefined
      ? draft !== "" || kind !== "Cloudflare" || records || Object.values(values).some(Boolean)
      : replace || records !== account.manage_records;
  const { pending, save, editable } = useIntegration(profile, changed);
  if (account === undefined && item !== NEW) return <Unavailable />;
  const pinned = file.some((row) => row.name === item);
  const name = draft.trim();
  const taken = account === undefined && [...accounts, ...file].some((row) => row.name === name);
  const invalid = taken || !/^[a-z](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(name);
  const credentials: Schemas["DnsCredentials"] =
    kind === "Cloudflare"
      ? { kind: "cloudflare", api_token: values.token.trim() }
      : {
          kind: "ovh",
          endpoint,
          application_key: values.key.trim(),
          application_secret: values.secret.trim(),
          consumer_key: values.consumer.trim(),
        };
  const missing = replace && Object.values(credentials).includes("");
  const secret = (label: string, key: keyof typeof blank) => (
    <Input
      key={key}
      label={label}
      secureTextEntry
      value={values[key]}
      onChangeText={(text) => {
        setValues((current) => ({ ...current, [key]: text }));
      }}
    />
  );
  function done(text: string) {
    router.back();
    toast(text);
  }
  return (
    <>
      <Stack.Screen options={{ title: account?.name ?? "New provider" }} />
      {pinned || !editable ? (
        <Section
          {...(pinned
            ? { footer: "The host configuration has an account with this name, which is used." }
            : {})}
        >
          {account === undefined ? null : <Row title={account.name} detail={describe(account)} />}
        </Section>
      ) : (
        <>
          <Section
            title="Account"
            {...(account !== undefined || draft === "" || !invalid
              ? {}
              : {
                  footer: taken
                    ? "Another provider has this name."
                    : "Start with a letter, then use lowercase letters, digits and hyphens.",
                })}
          >
            {account === undefined ? (
              <Input label="Name" value={draft} onChangeText={setName} placeholder="example-zone" />
            ) : (
              <Toggle
                title="Replace credentials"
                value={replace}
                onChange={(next) => {
                  setValues(blank);
                  setReplace(next);
                }}
              />
            )}
            {replace && (
              <Menu
                label="Provider"
                choices={["Cloudflare", "OVH"] as const}
                value={kind}
                onChange={(value) => {
                  setValues(blank);
                  choose(value);
                }}
              />
            )}
            {replace && kind === "Cloudflare" && secret("API token", "token")}
            {replace && kind === "OVH" && (
              <Menu label="Region" choices={regions} value={endpoint} onChange={region} />
            )}
            {replace && kind === "OVH" && secret("Application key", "key")}
            {replace && kind === "OVH" && secret("Application secret", "secret")}
            {replace && kind === "OVH" && secret("Consumer key", "consumer")}
          </Section>
          <Section
            footer={
              records
                ? "piqueld creates, changes and deletes route records in these zones."
                : "You keep route records up to date yourself."
            }
          >
            <Toggle title="Manage DNS records" value={records} onChange={manage} />
          </Section>
          <Section>
            <Button
              primary
              title={replace ? "Check and save" : "Save"}
              disabled={
                pending || invalid || missing || (!replace && records === account?.manage_records)
              }
              onPress={() => {
                const body = { manage_records: records, ...(replace ? { credentials } : {}) };
                save(
                  `Save ${name}?`,
                  (records
                    ? "piqueld may create, change and delete route records in these zones."
                    : "Route records stay under your control.") +
                    (replace
                      ? ` ${kind} checks the new credentials first.`
                      : " The credentials stay the same."),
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
                    done(`Saved ${name}`);
                  },
                );
              }}
            />
          </Section>
        </>
      )}
      {account !== undefined && editable && (
        <Section>
          <Button
            destructive
            title="Delete provider"
            disabled={pending}
            onPress={() => {
              save(
                `Delete ${account.name}?`,
                pinned
                  ? "The configured provider stays active."
                  : "Existing records stay. Renewals and future DNS changes using this provider may fail.",
                "Delete",
                true,
                (client, signal) =>
                  settle(
                    client.DELETE("/api/v1/system/dns/providers/{name}", {
                      params: { path: { name: account.name } },
                      signal,
                    }),
                  ),
                () => {
                  done(`Deleted ${account.name}`);
                },
              );
            }}
          />
        </Section>
      )}
    </>
  );
}
