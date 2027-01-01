import type { Schemas } from "@piqueld/client";

import { Items, type PartProps } from "./config.tsx";
import { Input, Section } from "./ui.tsx";
import { fromText, toText } from "./variableText.ts";

type Values = Schemas["Variables"]["defaults"];

/** One variable, with its value as text in each place that sets one. */
interface Variable {
  name: string;
  base?: string | undefined;
  environments: Record<string, string | undefined>;
  previews?: string | undefined;
}

/** The values `read` gives for the variables, without those that have none. */
function values(variables: readonly Variable[], read: (variable: Variable) => string | undefined) {
  return Object.fromEntries(
    variables.flatMap((variable) => {
      const text = read(variable);
      return text === undefined || text.trim() === "" ? [] : [[variable.name, fromText(text)]];
    }),
  );
}

/** The application’s variables, with a value by default, in each environment and in previews. */
export function Variables(props: PartProps) {
  const { application, spec } = props;
  const base = spec.variables ?? {};
  const previews = spec.previews?.variables ?? {};
  const declared = Object.entries(spec.environments ?? {});
  const environments = [
    ...new Set([
      ...application.environments.map(({ name }) => name),
      ...declared.map(([name]) => name),
    ]),
  ].sort();
  const text = (from: Values, name: string) => {
    const value = from[name];
    return value === undefined ? undefined : toText(value);
  };
  const names = new Set(
    [base, previews, ...declared.map(([, { variables }]) => variables)].flatMap(Object.keys),
  );
  return (
    <Items<Variable>
      {...props}
      title="Variables"
      noun="variable"
      footer="Settings take a variable as ${{ vars.name }}. Variables aren’t secret."
      items={[...names].sort().map((name) => ({
        name,
        base: text(base, name),
        environments: Object.fromEntries(
          declared.map(([environment, { variables }]) => [environment, text(variables, name)]),
        ),
        previews: text(previews, name),
      }))}
      row={(variable) => {
        const own = [
          ...Object.entries(variable.environments).map(([name, value]) => ({ name, value })),
          { name: "previews", value: variable.previews },
        ].filter(({ value }) => value !== undefined);
        return {
          title: variable.name,
          detail: [
            variable.base ?? "No default",
            ...own.map(({ name, value = "" }) => `${name}: ${value}`),
          ].join("\n"),
        };
      }}
      empty={{ name: "", environments: {} }}
      valid={({ name, base, environments, previews }, others) =>
        name !== "" &&
        others.every((other) => other.name !== name) &&
        [base, previews, ...Object.values(environments)].some((value = "") => value.trim() !== "")
      }
      edit={(variables) => ({
        part: "variables",
        body: {
          value: {
            defaults: values(variables, ({ base }) => base),
            environments: Object.fromEntries(
              environments.map((name) => [
                name,
                values(variables, (variable) => variable.environments[name]),
              ]),
            ),
            previews: values(variables, ({ previews }) => previews),
          },
        },
      })}
      removal="Settings that use it need another value before the next deployment."
    >
      {(variable, change) => (
        <>
          <Section>
            <Input
              label="Name"
              placeholder="domain"
              value={variable.name}
              onChangeText={(name) => {
                change({ name: name.trim() });
              }}
            />
          </Section>
          <Section
            title="Value"
            footer="Whole numbers, true and false keep their type. Put quotes around one to keep it as text."
          >
            <Input
              label="Default"
              placeholder="No default"
              value={variable.base ?? ""}
              onChangeText={(value) => {
                change({ base: value });
              }}
            />
            {environments.map((name) => (
              <Input
                key={name}
                label={`In ${name}`}
                placeholder="The default"
                value={variable.environments[name] ?? ""}
                onChangeText={(value) => {
                  change({ environments: { ...variable.environments, [name]: value } });
                }}
              />
            ))}
            <Input
              label="In previews"
              placeholder="The default"
              value={variable.previews ?? ""}
              onChangeText={(value) => {
                change({ previews: value });
              }}
            />
          </Section>
        </>
      )}
    </Items>
  );
}
