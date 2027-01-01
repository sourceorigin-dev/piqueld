import type { Schemas } from "@piqueld/client";

/** Part of a change: text, or a block of commands. */
interface Part {
  text: string;
  code: boolean;
}

/** A change, split for display. */
interface Change {
  /** What the change is about, when it opens with a few words and a colon. */
  lead?: string;
  parts: Part[];
}

/** A titled group of changes. */
export interface Group {
  title: string;
  /** Whether the group lists what to do before updating. */
  breaking: boolean;
  changes: Change[];
}

/** Split a change into text and commands, which the notes put on lines of their own. */
function change(text: string, leads: boolean): Change {
  const named = leads ? /^([^:.\n]{1,48}): (.+)$/su.exec(text) : null;
  const parts: Part[] = [];
  (named?.[2] ?? text).split("\n").forEach((line, i) => {
    const code = i > 0 && !/^[A-Z][a-z]* /u.test(line);
    const last = parts.at(-1);
    if (last?.code === code) last.text += `\n${line}`;
    else parts.push({ text: line, code });
  });
  return { ...(named?.[1] === undefined ? {} : { lead: named[1] }), parts };
}

/**
 * A build's notes by section. It leaves out the lists of pull requests, which
 * come without a title, and the count of smaller changes, which `rest` gives.
 */
export function groups({ sections }: Schemas["ReleaseNotes"]): Group[] {
  return sections.flatMap(({ heading, changes }) =>
    typeof heading !== "string" || changes.length === 0
      ? []
      : [
          {
            title: heading,
            breaking: heading.startsWith("Breaking"),
            changes: changes.map((text) => change(text, heading === "Highlights")),
          },
        ],
  );
}

/** How many changes of a build need attention before updating. */
export function breakingCount(notes: Schemas["ReleaseNotes"]): number {
  return groups(notes)
    .filter(({ breaking }) => breaking)
    .reduce((count, { changes }) => count + changes.length, 0);
}

/** What a build changed besides its `groups`, such as `14 other fixes and performance improvements`. */
export function rest({ sections }: Schemas["ReleaseNotes"]): string | undefined {
  for (const { heading, changes } of sections) {
    const [, title, count] = /^(.+) · (\d+)$/u.exec(heading ?? "") ?? [];
    if (changes.length === 0 && title !== undefined && count !== undefined)
      return `${count} ${title.charAt(0).toLowerCase()}${title.slice(1)}`;
  }
  return undefined;
}

/** A version for people: a nightly's timestamp becomes its date, such as `0.4.0 nightly, Jan 1`. */
export function versionName(number: string): string {
  const [, base, year, month, date] =
    /^(.+)-nightly\.(\d{4})(\d{2})(\d{2})T\d+$/u.exec(number) ?? [];
  if (base === undefined) return number === "package" ? "the NixOS package" : number;
  const built = new Date(Number(year), Number(month) - 1, Number(date));
  return `${base} nightly, ${built.toLocaleDateString([], { month: "short", day: "numeric" })}`;
}
