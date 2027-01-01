import type { Schemas } from "@piqueld/client";

import { Choice, Items, NumberInput, type PartProps } from "./config.tsx";
import { Input, Section } from "./ui.tsx";

const random = { type: "random", bytes: 32, encoding: "hex" } as const;
const rsa = { type: "rsa", bits: 3072 } as const;

/** The secrets piqueld generates, so that they need no value from anyone. */
export function GeneratedSecrets(props: PartProps) {
  return (
    <Items<Schemas["SecretDeclaration"]>
      {...props}
      title="Generated secrets"
      noun="generated secret"
      footer="piqueld makes a value for each environment when a deployment first uses it."
      items={props.spec.secrets ?? []}
      row={({ name, generate }) => ({
        title: name,
        detail:
          generate.type === "rsa"
            ? `RSA key, ${String(generate.bits)} bits`
            : `${String(generate.bytes)} random bytes, ${generate.encoding}`,
      })}
      empty={{ name: "", generate: random }}
      valid={({ name, generate }, others) =>
        name !== "" &&
        others.every((other) => other.name !== name) &&
        (generate.type === "rsa" || (generate.bytes >= 16 && generate.bytes <= 512))
      }
      edit={(value) => ({ part: "generated-secrets", body: { value } })}
      removal="Values it already generated are kept."
    >
      {({ name, generate }, change) => (
        <Section footer="A value is never replaced: a change applies to environments that have none yet. Add it to a service under Secret files.">
          <Input
            label="Name"
            placeholder="session-key"
            value={name}
            onChangeText={(text) => {
              change({ name: text.trim() });
            }}
          />
          <Choice
            label="Generates"
            options={{ "Random bytes": "random", "RSA key": "rsa" } as const}
            value={generate.type}
            onChange={(type) => {
              change({ generate: type === "rsa" ? rsa : random });
            }}
          />
          {generate.type === "rsa" ? (
            <Choice
              label="Bits"
              options={{ "2048": 2048, "3072": 3072, "4096": 4096 }}
              value={generate.bits}
              onChange={(bits) => {
                change({ generate: { ...generate, bits } });
              }}
            />
          ) : (
            <NumberInput
              label="Bytes, from 16 to 512"
              value={generate.bytes}
              onChange={(bytes) => {
                change({ generate: { ...generate, bytes: bytes ?? 0 } });
              }}
            />
          )}
          {generate.type === "rsa" ? null : (
            <Choice
              label="Written as"
              options={{ Hexadecimal: "hex", "URL-safe Base64": "base64url" } as const}
              value={generate.encoding}
              onChange={(encoding) => {
                change({ generate: { ...generate, encoding } });
              }}
            />
          )}
        </Section>
      )}
    </Items>
  );
}
