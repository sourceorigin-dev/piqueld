import { isRecord } from "./json.ts";

/** A line of output, split for display. */
interface Parsed {
  /** `bad` for an error, `warn` for a warning, `muted` for a debugging line, else absent. */
  tone?: "bad" | "warn" | "muted";
  text: string;
  /** The values logged with the text, as `key=value` pairs. */
  fields?: string;
}

const levels: Record<string, Parsed["tone"]> = {
  trace: "muted",
  debug: "muted",
  info: undefined,
  notice: undefined,
  log: undefined,
  warn: "warn",
  warning: "warn",
  error: "bad",
  err: "bad",
  critical: "bad",
  crit: "bad",
  fatal: "bad",
  panic: "bad",
};
const names = Object.keys(levels).join("|");

/** What a terminal acts on instead of showing: colours, titles, links and control characters. */
const controls = new RegExp(
  String.raw`\u001b(?:\[[^@-~]*[@-~]|[\]P^_].*?(?:\u0007|\u001b\\)|.)|[\0-\u0008\u000a-\u001f\u007f\u202a-\u202e\u2066-\u2069]`,
  "gu",
);
const stamp =
  /^\[?(?:\d{4}[-/]\d\d[-/]\d\d[T ])?\d\d:\d\d:\d\d(?:[.,]\d+)?(?: ?(?:Z|UTC|[+-]\d\d:?\d\d))?\]?[ \t]*/u;
/** A level that opens the line, such as `[error] `, ` INFO ` or `LOG:  `, after a process number. */
const opening = new RegExp(
  String.raw`^(\s*(?:\[\d+\]\s*)?)[[<(]?(${names})(?:[\])>]:?|:)?(?:\s+|$)`,
  "iu",
);
/** A level in capitals near the start, as in `app.worker - ERROR - message`. */
const inside = new RegExp(String.raw`^.{0,60}?\b(${names.toUpperCase()})\b`, "u");
/** What makes a line of stderr without a level an error. */
const failure =
  /\b(?:\w*error|\w*exception|fatal|panic(?:ked)?|failed|unable|refused|timed out)\b/iu;
/** A line of a web server's access log: the client, the request, its status and the rest. */
const access = /^(\S+) \S+ \S+ \[[^\]]+\] "([A-Z]+ \S+)[^"]*" (\d{3}) (.+)$/u;
/** Text that ends in `key=value` pairs. */
const trailing = /^(.*?[^\s=])\s+((?:[\w.]+=(?:"[^"]*"|\S+)\s*)+)$/u;
const pair = /([\w.@/-]+)=("(?:[^"\\]|\\.)*"|\S*)/gu;

const texts = ["message", "msg", "event"];
const severities = ["level", "severity", "lvl"];
const hidden = new Set([
  "time",
  "timestamp",
  "ts",
  "@timestamp",
  "fields",
  ...texts,
  ...severities,
]);

function show(value: unknown): string {
  return typeof value === "string" ? value : JSON.stringify(value);
}

/** A level by name, or by number as pino writes it. */
function tone(level: unknown): Parsed["tone"] {
  if (typeof level === "number")
    return level >= 50 ? "bad" : level >= 40 ? "warn" : level < 30 ? "muted" : undefined;
  return typeof level === "string" ? levels[level.toLowerCase()] : undefined;
}

/** A structured line, or nothing unless it has a text to lead with. */
function structured(values: Record<string, unknown>): Parsed | undefined {
  const text = texts.map((key) => values[key]).find((value) => typeof value === "string");
  if (typeof text !== "string") return undefined;
  const fields = Object.entries(values)
    .filter(([key]) => !hidden.has(key))
    .map(([key, value]) => `${key}=${show(value)}`)
    .join(" ");
  const found = tone(severities.map((key) => values[key]).find((value) => value !== undefined));
  return {
    text,
    ...(found === undefined ? {} : { tone: found }),
    ...(fields === "" ? {} : { fields }),
  };
}

/** The values of a JSON object, with those of its nested `fields`, or of `key=value` pairs. */
function values(message: string): Record<string, unknown> | undefined {
  if (message.startsWith("{"))
    try {
      const data: unknown = JSON.parse(message);
      if (!isRecord(data)) return undefined;
      const { fields } = data;
      return typeof fields === "object" ? { ...data, ...fields } : data;
    } catch {
      return undefined;
    }
  if (!/^[\w.@/-]+=/u.test(message)) return undefined;
  return Object.fromEntries(
    Array.from(message.matchAll(pair), ([, key = "", value = ""]) => [
      key,
      value.startsWith('"') ? value.slice(1, -1).replaceAll('\\"', '"') : value,
    ]),
  );
}

/** A line as a terminal leaves it: a progress line keeps only what it was last rewritten to. */
function printed(raw: string): string {
  return raw.replace(/^.*\r(?=[^\r])/u, "").replace(controls, "");
}

/**
 * Splits a line that a service or a build wrote. It understands JSON,
 * `key=value` pairs, access logs, and text that opens with a level. `dated` also removes
 * a time at the start, for a line shown beside its own.
 */
export function parseLine(
  raw: string,
  { stderr, dated }: { stderr: boolean; dated: boolean },
): Parsed {
  const message = printed(raw);
  const data = values(message);
  const known = data === undefined ? undefined : structured(data);
  if (known !== undefined) return known;
  const [, client, request, status = "", size] = access.exec(message) ?? [];
  if (client !== undefined && request !== undefined && size !== undefined)
    return {
      text: `${request} ${status}`,
      fields: `${client} ${size}`,
      ...(status.startsWith("5") ? { tone: "bad" } : {}),
    };
  const text = dated ? message.replace(stamp, "") : message;
  const [all, before = "", level] = opening.exec(text) ?? [];
  const found =
    level !== undefined
      ? tone(level)
      : (tone(inside.exec(text)?.[1]) ??
        (/^error\b/iu.test(text) || (stderr && failure.test(text)) ? "bad" : undefined));
  const rest = all === undefined ? text : before.trimStart() + text.slice(all.length);
  const [, lead = rest, fields] = trailing.exec(rest) ?? [];
  return {
    text: lead === "" ? text : lead,
    ...(fields === undefined ? {} : { fields }),
    ...(found === undefined ? {} : { tone: found }),
  };
}
