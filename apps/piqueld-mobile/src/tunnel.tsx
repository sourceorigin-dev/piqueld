import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Alert } from "react-native";

import { Read } from "./browse.tsx";
import { ProviderList } from "./dns.tsx";
import { Menu } from "./filters.tsx";
import { Editor, Input, readResult, useIntegration, type Connection } from "./integration.tsx";
import { Button, Row, Section } from "./ui.tsx";

type State = Schemas["TunnelState"];
const impact =
  "Cloudflare will handle HTTPS and see unencrypted requests for every public route. Ports 80 and 443 on the host will close.";
const modes = ["Create", "Import"] as const;

export function Tunnel({ profile }: Connection) {
  return (
    <Read<State>
      profile={profile}
      sensitive
      resource="cloudflare-tunnel"
      label="Cloudflare Tunnel"
      sample={() => ({ mode: "direct", public: { enabled: true, pinned: false } })}
      load={(client, signal) => readResult(settle(client.GET("/api/v1/system/tunnel", { signal })))}
    >
      {(state) => (
        <Section>
          <Editor
            title="Cloudflare Tunnel"
            value={state.tunnel?.connected === true ? "Connected" : state.mode}
            detail={
              state.tunnel?.message ??
              (state.public.enabled
                ? "Public routes use ports 80 and 443"
                : "Public traffic is off")
            }
          >
            <Controls profile={profile} state={state} key={state.tunnel?.id ?? "setup"} />
          </Editor>
        </Section>
      )}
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
      (result) => {
        Alert.alert("Public traffic updated", result.tunnel?.message ?? result.mode);
      },
    );
  }
  function connect(body: Schemas["TunnelChange"]) {
    const target =
      body.kind === "create"
        ? [body.owner.provider, body.owner.account_id, body.owner.name].join(" • ")
        : body.kind === "connect"
          ? body.id
          : "Imported credentials";
    change(body, "Connect tunnel", target + "\n" + impact, false);
  }
  return (
    <>
      {tunnel !== undefined && (
        <Row
          title={tunnel.owner?.name ?? "Tunnel ID"}
          detail={tunnel.id}
          value={pinned ? "Configured" : tunnel.source}
        />
      )}
      {blocked && <Row title="Host configuration turns public traffic off" />}
      {state.off === true && <Row title="Host configuration turns tunnels off" />}
      {connectable && (tunnel === undefined || tunnel.source === "missing") && (
        <SetupForm profile={profile} pending={pending} connect={connect} />
      )}
      {connectable && tunnel?.source === "stored" && !tunnel.connected && (
        <Button
          title={active ? "Retry connection" : "Connect tunnel"}
          disabled={pending}
          onPress={() => {
            connect({ kind: "connect", id: tunnel.id });
          }}
        />
      )}
      {editable && !pinned && tunnel !== undefined && (
        <>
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
                  () => {
                    Alert.alert("Public traffic turned off");
                  },
                );
              }}
            />
          )}
          {tunnel.selected && !blocked && (
            <Button
              title="Switch to ports 80 and 443"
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
        </>
      )}
      {editable && saved !== undefined && (pinned || !active) && (
        <>
          {pinned && <Row title="Unused saved tunnel" detail={saved.id} />}
          <Button
            title={pinned ? "Forget saved tunnel" : "Forget tunnel"}
            destructive
            disabled={pending}
            onPress={() => {
              change(
                { kind: "forget", id: saved.id },
                "Forget tunnel",
                "Remove saved credentials for " +
                  saved.id +
                  " from piqueld. The tunnel stays in Cloudflare." +
                  (pinned ? " The configured tunnel stays in use." : ""),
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
                  "Permanently delete " +
                    saved.id +
                    " in Cloudflare and remove the saved credentials.",
                );
              }}
            />
          )}
        </>
      )}
      {!editable && tunnel === undefined && (
        <Row title="No tunnel" detail="Setup requires settings:manage." />
      )}
    </>
  );
}

function SetupForm(props: Setup) {
  const [mode, setMode] = useState<(typeof modes)[number]>("Create");
  return (
    <>
      <Menu label="Setup" choices={modes} value={mode} onChange={setMode} />
      {mode === "Import" ? (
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
              <Row
                title="Add a Cloudflare provider in DNS"
                detail="Name the provider and grant Cloudflare Tunnel Edit on the account."
              />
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
      <Input label="Tunnel credentials JSON" secureTextEntry value={secret} onChangeText={set} />
      <Button
        title="Import and connect"
        disabled={pending || secret.trim() === ""}
        onPress={() => {
          connect({ kind: "import", credentials: secret.trim() });
        }}
      />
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
      <Menu
        label="DNS provider"
        choices={[...providers.keys()]}
        value={provider}
        onChange={select}
      />
      <Read<Schemas["TunnelAccounts"]>
        profile={props.profile}
        sensitive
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
            <Row title="No accounts found" detail="Check the token’s zone access." />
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
  const choices = accounts.map((a) => a.name + " · " + a.id);
  const [account, setAccount] = useState(accounts.length === 1 ? (choices[0] ?? "") : "");
  const [name, set] = useState("piqueld");
  const selected = accounts[choices.indexOf(account)];
  const placeholder = "Choose an account";
  return (
    <>
      <Menu
        label="Account"
        choices={account === "" ? [placeholder, ...choices] : choices}
        value={account === "" ? placeholder : account}
        onChange={(value) => {
          if (value !== placeholder) setAccount(value);
        }}
      />
      <Input label="Tunnel name" value={name} onChangeText={set} />
      <Row
        title={managed ? "Managed DNS" : "Manual DNS"}
        detail={
          managed
            ? "piqueld will create proxied CNAME records in this provider’s zones."
            : "Point each public hostname at the tunnel yourself."
        }
      />
      <Button
        title="Create and connect tunnel"
        disabled={pending || selected === undefined || name.trim() === ""}
        onPress={() => {
          if (selected !== undefined)
            connect({
              kind: "create",
              owner: { provider, account_id: selected.id, name: name.trim() },
            });
        }}
      />
    </>
  );
}
