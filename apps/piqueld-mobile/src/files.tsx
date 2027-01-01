import type { Schemas } from "@piqueld/client";

import { Choice, Items, type PartProps, type ServicePartProps } from "./config.tsx";
import type { Configuration } from "./commands.ts";
import { Input, Section } from "./ui.tsx";

/** A file with both of the places its content can come from, of which one is set. */
interface File {
  target: string;
  mode: string;
  content: string | null;
  path: string | null;
}

/** The read-only files one service gets. */
export function Files({ service, ...props }: ServicePartProps) {
  const hasRepository = props.spec.manifest !== null && props.spec.manifest !== undefined;
  return (
    <Items<File>
      {...props}
      noun="file"
      footer="Read-only, and the same in every environment: a file’s content never takes variables."
      items={(service.files ?? []).map(({ target, mode, ...from }) => ({
        target,
        mode,
        content: "content" in from ? from.content : null,
        path: "path" in from ? from.path : null,
      }))}
      row={({ target, path }) => ({
        title: target,
        detail: path === null ? "Written here" : `From ${path} in the manifest’s repository`,
      })}
      empty={{ target: "", mode: "0444", content: "", path: null }}
      valid={({ target, mode, path }) =>
        target.startsWith("/") && /^0?[0-7]{3}$/.test(mode) && path !== ""
      }
      edit={(files) => ({
        service: service.name,
        part: "files",
        body: {
          value: files.map(({ target, mode, content, path }): Schemas["ServiceFile"] =>
            path === null ? { target, mode, content: content ?? "" } : { target, mode, path },
          ),
        },
      })}
      removal="The service stops seeing it once you deploy."
    >
      {({ target, mode, content, path }, change) => (
        <>
          <Section footer="The mode is who can read it: 0444 is everyone, 0400 only the owner.">
            <Input
              label="Path in the container"
              placeholder="/etc/nginx/conf.d/default.conf"
              value={target}
              onChangeText={(text) => {
                change({ target: text.trim() });
              }}
            />
            <Input
              label="Mode"
              placeholder="0444"
              keyboardType="number-pad"
              value={mode}
              onChangeText={(text) => {
                change({ mode: text });
              }}
            />
          </Section>
          <Section title="Content">
            {hasRepository || path !== null ? (
              <Choice
                label="Comes from"
                options={{ "Written here": false, "The manifest’s repository": true }}
                value={path !== null}
                onChange={(fetched) => {
                  change(fetched ? { content: null, path: "" } : { content: "", path: null });
                }}
              />
            ) : null}
            {path === null ? (
              <Input
                label="Text"
                multiline
                value={content ?? ""}
                onChangeText={(text) => {
                  change({ content: text });
                }}
              />
            ) : (
              <Input
                label="Path in the repository"
                placeholder="deploy/default.conf"
                value={path}
                onChangeText={(text) => {
                  change({ path: text.trim() });
                }}
              />
            )}
          </Section>
        </>
      )}
    </Items>
  );
}

/** Secrets mounted as files, for a service or a job. */
export function SecretFiles({
  mounts,
  edit,
  ...props
}: PartProps & {
  title?: string;
  mounts: readonly Schemas["SecretMount"][];
  edit: (mounts: Schemas["SecretMount"][]) => Configuration;
}) {
  return (
    <Items
      {...props}
      noun="secret file"
      footer="Each holds the value of a secret, which the program reads from its path."
      items={mounts}
      row={({ name, target }) => ({ title: name, detail: target })}
      empty={{ name: "", target: "/run/secrets/" }}
      valid={({ name, target }) => name !== "" && /^\/.*[^/]$/.test(target)}
      edit={edit}
      removal="The secret keeps its value. Its file goes once you deploy."
    >
      {({ name, target }, change) => (
        <Section footer="Name a secret from the application’s Secrets screen, or one piqueld generates.">
          <Input
            label="Secret"
            placeholder="db-password"
            value={name}
            onChangeText={(text) => {
              const next = text.trim();
              change({
                name: next,
                ...(target === `/run/secrets/${name}` ? { target: `/run/secrets/${next}` } : {}),
              });
            }}
          />
          <Input
            label="Path in the container"
            value={target}
            onChangeText={(text) => {
              change({ target: text.trim() });
            }}
          />
        </Section>
      )}
    </Items>
  );
}

/** The secrets one service reads as files. */
export function Secrets({ service, ...props }: ServicePartProps) {
  return (
    <SecretFiles
      {...props}
      mounts={service.secrets ?? []}
      edit={(value) => ({ service: service.name, part: "secrets", body: { value } })}
    />
  );
}
