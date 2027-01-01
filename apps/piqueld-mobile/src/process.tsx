import { argumentRows } from "./arguments.tsx";
import type { Configuration } from "./commands.ts";
import { Form, Items, type PartProps, type ServicePartProps } from "./config.tsx";
import { Input, Section } from "./ui.tsx";

/** Names with a value each, such as environment variables. */
export function Pairs({
  values,
  edit,
  ...props
}: PartProps & {
  title?: string;
  noun: string;
  footer: string;
  removal: string;
  values: Record<string, string>;
  edit: (values: Record<string, string>) => Configuration;
}) {
  return (
    <Items
      {...props}
      items={Object.entries(values).map(([name, value]) => ({ name, value }))}
      row={({ name, value }) => ({ title: name, detail: value })}
      empty={{ name: "", value: "" }}
      valid={({ name }, others) => name !== "" && others.every((other) => other.name !== name)}
      edit={(pairs) => edit(Object.fromEntries(pairs.map(({ name, value }) => [name, value])))}
    >
      {({ name, value }, change) => (
        <Section footer="${{ vars.name }} takes the value of a variable.">
          <Input
            label="Name"
            placeholder="LOG_LEVEL"
            value={name}
            onChangeText={(text) => {
              change({ name: text.trim() });
            }}
          />
          <Input
            label="Value"
            multiline
            value={value}
            onChangeText={(text) => {
              change({ value: text });
            }}
          />
        </Section>
      )}
    </Items>
  );
}

/** The environment variables of one service. */
export function Environment({ service, ...props }: ServicePartProps) {
  return (
    <Pairs
      {...props}
      noun="variable"
      footer="Every replica gets them. Mount passwords and keys as secrets instead."
      removal="The service stops getting it once you deploy."
      values={service.environment ?? {}}
      edit={(value) => ({ service: service.name, part: "environment", body: { value } })}
    />
  );
}

/** The command one service runs in place of its image’s own. */
export function Process({ service, ...context }: ServicePartProps) {
  const saved = { command: service.command ?? [], arguments: service.arguments ?? [] };
  return (
    <Form
      {...context}
      noun="command"
      saved={saved}
      empty={saved}
      valid={() => true}
      edit={(body) => ({ service: service.name, part: "process", body })}
    >
      {(process, change) => (
        <>
          <Section
            title="Command"
            footer="Replaces the image’s entrypoint. Leave it empty to keep it."
          >
            {argumentRows(
              process.command,
              (command) => {
                change({ command });
              },
              "Program",
            )}
          </Section>
          <Section
            title="Arguments"
            footer="Replace the image’s default arguments. One per field: spaces are literal, and no shell reads them."
          >
            {argumentRows(process.arguments, (values) => {
              change({ arguments: values });
            })}
          </Section>
        </>
      )}
    </Form>
  );
}
