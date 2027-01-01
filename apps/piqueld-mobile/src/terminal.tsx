import { requireNativeModule } from "expo";
import { useEffect, useRef, useState } from "react";
import { Alert, Keyboard } from "react-native";

import { permitted } from "./commands.ts";
import type { EnvironmentProps as Props } from "./environment.tsx";
import { Menu } from "./filters.tsx";
import { profiles } from "./profileScreen.tsx";
import { Shown } from "./browse.tsx";
import { useRuntime } from "./runtime.tsx";
import { Button, Field, Row, Section } from "./ui.tsx";

interface NativeTerminal {
  open(request: {
    origin?: string;
    token?: string;
    target: string;
    environment: string;
    service: string;
    command: string[];
    interactive: boolean;
  }): Promise<void>;
}

export function Terminal(props: Props) {
  const { application, environment, profile } = props;
  const runtime = useRuntime(props);
  if (profile.origin !== undefined && !permitted(profile, application.id, "apps:exec"))
    return (
      <Section>
        <Row
          title="Command access required"
          detail="Ask an administrator for apps:exec on this application."
        />
      </Section>
    );
  if (environment.run_state === "stopped" || application.delete_intent || environment.delete_intent)
    return (
      <Section>
        <Row title="No running environment" />
      </Section>
    );
  return (
    <Shown reply={runtime} label="services">
      {({ observed }) => {
        const services = observed.services
          .filter((item) => item.observed_replicas > 0)
          .map((item) => item.name);
        return services[0] === undefined ? (
          <Section>
            <Row title="Nothing is running" detail="Pull to refresh once a replica has started." />
          </Section>
        ) : (
          <Launch {...props} key={environment.id} services={services} first={services[0]} />
        );
      }}
    </Shown>
  );
}

const modes = ["Interactive", "Output only"] as const;
const shell = ["/bin/sh"];

function Launch({
  profile,
  application,
  environment,
  services,
  first,
}: Props & { services: string[]; first: string }) {
  const [selected, select] = useState(first);
  const service = services.includes(selected) ? selected : first;
  const [mode, setMode] = useState<(typeof modes)[number]>("Interactive");
  const [command, setCommand] = useState(shell);
  const [opening, setOpening] = useState<string>();
  const active = useRef<AbortController | null>(null);
  useEffect(
    () => () => {
      active.current?.abort();
    },
    [],
  );
  const target = `${application.name} / ${environment.name}`;
  const sample = profile.origin === undefined;

  async function launch(service: string, command: string[], interactive: boolean) {
    if (active.current !== null) return;
    Keyboard.dismiss();
    const controller = new AbortController();
    active.current = controller;
    setOpening(service);
    try {
      const terminal = requireNativeModule<NativeTerminal>("PiqueldTerminal");
      const options = { target, service, environment: environment.id, command, interactive };
      if (profile.origin === undefined) await terminal.open(options);
      else {
        const origin = profile.origin;
        await profiles.change(
          profile,
          controller.signal,
          async (_, current, token) => {
            const app = current.applications.find((item) => item.id === application.id);
            const env = app?.environments.find((item) => item.id === environment.id);
            if (
              !permitted(current, application.id, "apps:exec") ||
              app?.name !== application.name ||
              env?.name !== environment.name ||
              env.run_state === "stopped" ||
              app.delete_intent ||
              env.delete_intent
            )
              throw new Error("The environment or your access changed. Refresh and try again.");
            await terminal.open({ ...options, origin, token });
          },
          { application: application.id, environment: environment.id },
        );
      }
    } catch (error) {
      if (!controller.signal.aborted)
        Alert.alert(
          "Couldn’t open terminal",
          error instanceof Error ? error.message : String(error),
        );
    } finally {
      active.current = null;
      setOpening(undefined);
    }
  }

  return (
    <>
      <Section
        title="Open a shell"
        footer={
          sample
            ? "Offline sample. No commands leave this device."
            : "Opens in one running replica, with its secrets, mounts and network access. Leaving the app closes every terminal, though a command may keep running in its container."
        }
      >
        {services.map((name) => (
          <Row
            key={name}
            title={name}
            icon="apple.terminal"
            busy={opening === name}
            hint="Opens a shell in this service"
            onPress={() => {
              void launch(name, shell, true);
            }}
          />
        ))}
      </Section>
      {sample ? null : (
        <Section
          title="Run a command"
          footer="One argument per field. Spaces are literal. Start a shell yourself for pipes or redirection."
        >
          {services.length === 1 ? null : (
            <Menu choices={services} label="Service" value={service} onChange={select} />
          )}
          <Menu label="Mode" choices={modes} value={mode} onChange={setMode} />
          {command.map((value, i) => {
            const label = i === 0 ? "Program" : `Argument ${String(i)}`;
            return (
              <Field
                key={i}
                label={label}
                placeholder={label}
                autoCorrect={false}
                autoCapitalize="none"
                value={value}
                onChangeText={(text) => {
                  setCommand(command.map((arg, index) => (index === i ? text : arg)));
                }}
              />
            );
          })}
          <Button
            title="Add argument"
            onPress={() => {
              setCommand([...command, ""]);
            }}
          />
          {command.length > 1 && (
            <Button
              title="Remove last argument"
              onPress={() => {
                setCommand(command.slice(0, -1));
              }}
            />
          )}
          <Button
            title={`Run in ${service}`}
            disabled={
              opening !== undefined ||
              (command[0]?.trim() ?? "") === "" ||
              command.some((arg) => arg.includes("\0"))
            }
            onPress={() => {
              void launch(service, command, mode === "Interactive");
            }}
          />
        </Section>
      )}
    </>
  );
}
