import type { Schemas } from "@piqueld/client";

import { Choice, Form, type ServicePartProps } from "./config.tsx";
import { Pairs } from "./process.tsx";
import { Input, Section } from "./ui.tsx";

type Source = Schemas["Source"];
const origins = {
  "Container image": "image",
  "Git repository": "git",
  "Manifest’s repository": "self",
} as const;

/** A source as fields, which keep what was typed for each origin while another is chosen. */
interface Draft {
  origin: (typeof origins)[keyof typeof origins];
  image: string;
  url: string;
  branch: string;
  commit: string;
  dockerfile: string;
  context: string;
  target: string;
  args: Record<string, string>;
}

function draftOf(source: Source): Draft {
  const git = source.type === "git" ? source : undefined;
  const repository = git === undefined || git.repository === "self" ? undefined : git.repository;
  return {
    origin: git === undefined ? "image" : repository === undefined ? "self" : "git",
    image: source.type === "image" ? source.image : "",
    url: repository?.url ?? "",
    branch: repository?.branch ?? "main",
    commit: repository?.commit ?? "",
    dockerfile: git?.build.dockerfile ?? "Dockerfile",
    context: git?.build.context ?? ".",
    target: git?.build.target ?? "",
    args: git?.build.args ?? {},
  };
}

function sourceOf({ origin, image, url, branch, commit, target, ...build }: Draft): Source {
  return origin === "image"
    ? { type: "image", image }
    : {
        type: "git",
        repository:
          origin === "self" ? "self" : { url, branch, commit: commit === "" ? null : commit },
        build: { type: "docker", ...build, target: target === "" ? null : target },
      };
}

/** What one service runs: an image, or a build of a repository’s Dockerfile. */
export function SourceForm({ service, at, path, ...props }: ServicePartProps) {
  const saved = draftOf(service.source);
  const edit = (next: Draft) =>
    ({ service: service.name, part: "source", body: { value: sourceOf(next) } }) as const;
  const args = (
    <Pairs
      {...props}
      title="Build arguments"
      noun="build argument"
      footer="Passed to the Dockerfile. They aren’t secret: the image records them."
      removal="The next build goes without it."
      path={`${path}/args`}
      at={at.slice(1)}
      values={saved.args}
      edit={(values) => edit({ ...saved, args: values })}
    />
  );
  if (at[0] === "args") return args;
  const choices = Object.fromEntries(
    Object.entries(origins).filter(
      ([, origin]) => origin !== "self" || saved.origin === "self" || Boolean(props.spec.manifest),
    ),
  );
  return (
    <>
      <Form<Draft>
        {...props}
        noun="source"
        saved={saved}
        empty={saved}
        valid={({ origin, image, url, branch, dockerfile, context }) =>
          origin === "image"
            ? image !== ""
            : dockerfile !== "" &&
              context !== "" &&
              (origin === "self" || (url !== "" && branch !== ""))
        }
        edit={edit}
      >
        {(draft, change) => {
          const field = (
            name: Exclude<keyof Draft, "origin" | "args">,
            label: string,
            placeholder: string,
          ) => (
            <Input
              label={label}
              placeholder={placeholder}
              value={draft[name]}
              onChangeText={(text) => {
                change({ [name]: text.trim() });
              }}
            />
          );
          return (
            <>
              <Section>
                <Choice
                  label="Comes from"
                  options={choices}
                  value={draft.origin}
                  onChange={(origin) => {
                    change({ origin });
                  }}
                />
                {draft.origin === "image"
                  ? field("image", "Container image", "nginx:alpine")
                  : null}
                {draft.origin === "git"
                  ? field("url", "Repository URL", "https://github.com/example/app.git")
                  : null}
                {draft.origin === "git" ? field("branch", "Branch", "main") : null}
                {draft.origin === "git"
                  ? field("commit", "Commit (optional)", "Newest on the branch")
                  : null}
              </Section>
              {draft.origin === "image" ? null : (
                <Section title="Build" footer="Both paths start from the repository’s root.">
                  {field("dockerfile", "Dockerfile", "Dockerfile")}
                  {field("context", "Build context", ".")}
                  {field("target", "Stage (optional)", "The last one")}
                </Section>
              )}
            </>
          );
        }}
      </Form>
      {saved.origin === "image" ? null : args}
    </>
  );
}
