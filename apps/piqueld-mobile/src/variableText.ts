import type { Schemas } from "@piqueld/client";

type Variable = Schemas["Variable"];

/** The variable typed as `text`: a boolean, an integer, or text, which quotes keep as text. */
export function fromText(text: string): Variable {
  if (/^".*"$/s.test(text)) return text.slice(1, -1);
  if (text === "true" || text === "false") return text === "true";
  const number = Number(text);
  return /^-?\d+$/.test(text) && Number.isSafeInteger(number) ? number : text;
}

/** The text `fromText` reads back as `value`. */
export function toText(value: Variable): string {
  return typeof value === "string" && (value.trim() === "" || fromText(value) !== value)
    ? `"${value}"`
    : String(value);
}
