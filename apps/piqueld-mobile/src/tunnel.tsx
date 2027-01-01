import { settle, type Schemas } from "@piqueld/client";
import { router } from "expo-router";
import { useState } from "react";

import { Read } from "./browse.tsx";
import { ProviderList } from "./dns.tsx";
import { Menu } from "./filters.tsx";
import { Input, readResult, useIntegration, type Connection } from "./integration.tsx";
import { Button, Headline, Row, Section } from "./ui.tsx";

type State = Schemas["TunnelState"];
const impact =
  "Cloudflare will handle HTTPS and see unencrypted requests for every public route. Ports 80 and 443 on the host will close.";
const modes = ["Create a tunnel", "Import credentials"] as const;

/** How public requests arrive: through a Cloudflare Tunnel or the host’s own ports. */
export function Tunnel({ profile }: Connection) {
  return (
    <Read<State>
      profile={profile}
      resource="cloudflare-tunnel"
      label="Cloudflare Tunnel"
      sample={() => ({ mode: "direct", public: { enabled: true, pinned: false } })}
      load={(client, signal) => readResult(settle(client.GET("/api/v1/system/tunnel", { signal })))}
    >
      {(state) => <Controls profile={profile} state={state} key={state.tunnel?.id ?? "setup"} />}
    </Read>
  );
}

interface Setup extends Connection {
  pending: boolean;
  connect: (body: Schemas["TunnelChange"]) => void;
}

function Controls({ profile, state }: Connection & { state: State }) {
  const { editable, pending, save } = useIntegration(profile);
  const tunnel = state.tunnel ?? undefined;
  const overridden = state.overridden ?? undefined;
  const active = state.mode === "tunnel";
  const blocked = state.public.pinned && !state.public.enabled;
  const pinned = tunnel?.source === "configured";
  const connectable = editable && !blocked && !pinned && state.off !== true;
  const saved = pinned ? overridden : tunnel;
  function change(
    body: Schemas["TunnelChange"],
    title: string,
    message: string,
    destructive = true,
  ) {
    save(
      title + "?",
      message,
      title,
      destructive,
      (client, signal) => settle(client.POST("/api/v1/system/tunnel", { signal, body })),
      "Public traffic updated",
    );
  }
  function connect(body: Schemas["TunnelChange"]) {
    const target =
      body.kind === "create"
        ? `${body.owner.name}, in account ${body.owner.account_id}`
        : body.kind === "connect"
          ? body.id
          : "Imported credentials";
    change(body, "Connect tunnel", target + "\n" + impact, false);
  }
  const connected = tunnel?.connected === true;
  const headline = !state.public.enabled
    ? { title: "Public traffic is off", tone: "muted" as const }
    : active
      ? connected
        ? { title: "Served through Cloudflare", tone: "ok" as const }
        : { title: "The tunnel isn’t connected", tone: "bad" as const }
      : { title: "Served from ports 80 and 443", tone: "ok" as const };
  return (
    <>
      <Headline
        {...headline}
        detail={
          tunnel?.message ??
          (blocked
            ? "The host configuration turns public traffic off."
            : state.off === true
              ? "The host configuration turns tunnels off."
              : active || !state.public.enabled
                ? ""
                : "Connect a tunnel to serve public routes without opening ports.")
        }
      />
      {tunnel !== undefined && (
        <Section {...(pinned ? { footer: "Set in the host configuration." } : {})}>
          <Row
            title={tunnel.owner?.name ?? "Tunnel"}
            code
            detail={tunnel.id}
            value={connected ? "Connected" : "Offline"}
            tone={connected ? "ok" : "muted"}
          />
        </Section>
      )}
      {connectable && (tunnel === undefined || tunnel.source === "missing") && (
        <SetupForm profile={profile} pending={pending} connect={connect} />
      )}
      {editable && !pinned && tunnel !== undefined && (
        <Section>
          {connectable && tunnel.source === "stored" && !connected && (
            <Button
              title={active ? "Retry connection" : "Connect tunnel"}
              disabled={pending}
              onPress={() => {
                connect({ kind: "connect", id: tunnel.id });
              }}
            />
          )}
          {tunnel.selected && !blocked && (
            <Button
              title="Use ports 80 and 443 instead"
              disabled={pending}
              onPress={() => {
                change(
                  { kind: "ports", id: tunnel.id },
                  "Open ports 80 and 443",
                  "Publish public routes directly on this host. The tunnel stays saved.",
                );
              }}
            />
          )}
          {active && !state.public.pinned && (
            <Button
              title="Turn off public traffic"
              destructive
              disabled={pending}
              onPress={() => {
                save(
                  "Turn off public traffic?",
                  "Stop serving every public route. Private routes stay online and the tunnel stays saved.",
                  "Turn off",
                  true,
                  (client, signal) =>
                    settle(
                      client.PUT("/api/v1/system/settings/{key}", {
                        params: { path: { key: "ingress.public" } },
                        signal,
                        body: { value: false },
                      }),
                    ),
                  "Public traffic turned off",
                );
              }}
            />
          )}
        </Section>
      )}
      {editable && saved !== undefined && (pinned || !active) && (
        <Section {...(pinned ? { footer: `Another tunnel is saved, ${saved.id}.` } : {})}>
          <Button
            title="Forget saved tunnel"
            destructive
            disabled={pending}
            onPress={() => {
              change(
                { kind: "forget", id: saved.id },
                "Forget tunnel",
                `Remove the saved credentials for ${saved.id} from piqueld. The tunnel stays in Cloudflare.${
                  pinned ? " The configured tunnel stays in use." : ""
                }`,
              );
            }}
          />
          {!pinned && saved.owner !== undefined && saved.owner !== null && (
            <Button
              title="Delete in Cloudflare"
              destructive
              disabled={pending}
              onPress={() => {
                change(
                  { kind: "delete", id: saved.id },
                  "Delete in Cloudflare",
                  `Permanently delete ${saved.id} in Cloudflare and remove the saved credentials.`,
                );
              }}
            />
          )}
        </Section>
      )}
    </>
  );
}

function SetupForm(props: Setup) {
  const [mode, setMode] = useState<(typeof modes)[number]>(modes[0]);
  return (
    <>
      <Section
        title="Connect a tunnel"
        footer="Cloudflare terminates HTTPS and sees unencrypted requests for every public route. Ports 80 and 443 close."
      >
        <Menu label="Start with" choices={modes} value={mode} onChange={setMode} />
      </Section>
      {mode === modes[1] ? (
        <ImportTunnel {...props} />
      ) : (
        <ProviderList profile={props.profile}>
          {({ accounts, file = [] }) => {
            const selected = new Map([...accounts, ...file].map((row) => [row.name, row]));
            const providers = new Map<string, boolean>();
            for (const [name, item] of selected)
              if (typeof name === "string" && item.kind === "cloudflare")
                providers.set(name, item.manage_records);
            const first = [...providers.keys()][0];
            return first === undefined ? (
              <Section footer="Its API token needs Cloudflare Tunnel Edit on the account.">
                <Row
                  title="Add a Cloudflare provider"
                  icon="globe"
                  onPress={() => {
                    router.push({
                      pathname: "/profiles/[profile]/connections/[connection]",
                      params: { profile: props.profile.id, connection: "dns" },
                    });
                  }}
                />
              </Section>
            ) : (
              <Create
                {...props}
                key={JSON.stringify([...providers])}
                first={first}
                providers={providers}
              />
            );
          }}
        </ProviderList>
      )}
    </>
  );
}

function ImportTunnel({ pending, connect }: Setup) {
  const [secret, set] = useState("");
  return (
    <>
      <Section>
        <Input label="Tunnel credentials JSON" secureTextEntry value={secret} onChangeText={set} />
      </Section>
      <Section>
        <Button
          primary
          title="Import and connect"
          disabled={pending || secret.trim() === ""}
          onPress={() => {
            connect({ kind: "import", credentials: secret.trim() });
          }}
        />
      </Section>
    </>
  );
}

function Create({
  first,
  providers,
  ...props
}: Setup & { first: string; providers: Map<string, boolean> }) {
  const [provider, select] = useState(first);
  return (
    <>
      {providers.size > 1 && (
        <Section>
          <Menu
            label="DNS provider"
            choices={[...providers.keys()]}
            value={provider}
            onChange={select}
          />
        </Section>
      )}
      <Read<Schemas["TunnelAccounts"]>
        profile={props.profile}
        resource={"cloudflare-accounts/" + provider}
        label="Cloudflare accounts"
        sample={() => ({ accounts: [{ id: "sample", name: "Example" }] })}
        load={(client, signal) =>
          readResult(
            settle(
              client.GET("/api/v1/system/tunnel/accounts/{provider}", {
                params: { path: { provider } },
                signal,
              }),
            ),
          )
        }
      >
        {({ accounts }) =>
          accounts.length === 0 ? (
            <Section>
              <Row title="No accounts found" detail="Check the token’s zone access." />
            </Section>
          ) : (
            <Owner
              key={JSON.stringify([provider, accounts])}
              {...props}
              provider={provider}
              accounts={accounts}
              managed={providers.get(provider) === true}
            />
          )
        }
      </Read>
    </>
  );
}
function Owner({
  accounts,
  provider,
  managed,
  pending,
  connect,
}: Setup & Schemas["TunnelAccounts"] & { provider: string; managed: boolean }) {
  const choices = accounts.map((a) => `${a.name} (${a.id})`);
  const [account, setAccount] = useState(accounts.length === 1 ? (choices[0] ?? "") : "");
  const [name, set] = useState("piqueld");
  const selected = accounts[choices.indexOf(account)];
  const placeholder = "Choose an account";
  return (
    <>
      <Section
        footer={
          managed
            ? "piqueld creates proxied CNAME records in this provider’s zones."
            : "Point each public hostname at the tunnel yourself."
        }
      >
        <Menu
          label="Account"
          choices={account === "" ? [placeholder, ...choices] : choices}
          value={account === "" ? placeholder : account}
          onChange={(value) => {
            if (value !== placeholder) setAccount(value);
          }}
        />
        <Input label="Tunnel name" value={name} onChangeText={set} />
      </Section>
      <Section>
        <Button
          primary
          title="Create and connect"
          disabled={pending || selected === undefined || name.trim() === ""}
          onPress={() => {
            if (selected !== undefined)
              connect({
                kind: "create",
                owner: { provider, account_id: selected.id, name: name.trim() },
              });
          }}
        />
      </Section>
    </>
  );
}
