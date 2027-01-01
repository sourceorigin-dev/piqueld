/**
 * The app's colours, in a light and a dark palette that follow the system
 * appearance. The neutrals use the system's semantic colours.
 */

import { PlatformColor, useColorScheme, type ColorValue } from "react-native";

/** What a status conveys, which picks its text colour. */
export type Tone = "ok" | "warn" | "bad" | "pending" | "muted";

/** The colours one appearance uses. */
export interface Palette {
  /** Behind the grouped sections. */
  page: ColorValue;
  /** A section's rows. */
  surface: ColorValue;
  /** A field or tile inside a section. */
  inset: ColorValue;
  /** Primary text. */
  ink: ColorValue;
  /** Secondary text. */
  muted: ColorValue;
  /** Hairlines between rows. */
  line: ColorValue;
  /** The highlight of a pressed row, and placeholder bars. */
  pressed: ColorValue;
  /** Buttons, links and the selected tab. */
  accent: string;
  /** Text on an accent-coloured button. */
  onAccent: string;
  /** Each tone's text colour. */
  tone: Record<Tone, string>;
}

/** The logo's colours, for the one card on each screen that leads it. They don't follow the appearance. */
export const brand = {
  ground: "#282035",
  ink: "#f3eefc",
  muted: "#b3a6c9",
  tone: {
    ok: "#7fdcbb",
    warn: "#ffc46b",
    bad: "#ff8b8f",
    pending: "#8fc1ff",
    muted: "#6d5f86",
  } satisfies Record<Tone, string>,
};

/** The font of logs, commits, images and commands. */
export const mono = "ui-monospace";

/** The neutrals iOS draws grouped lists with, in either appearance. */
const neutrals = {
  page: PlatformColor("systemGroupedBackground"),
  surface: PlatformColor("secondarySystemGroupedBackground"),
  inset: PlatformColor("tertiarySystemGroupedBackground"),
  ink: PlatformColor("label"),
  line: PlatformColor("separator"),
  pressed: PlatformColor("systemFill"),
};

const dark: Palette = {
  ...neutrals,
  accent: "#c3b0f5",
  onAccent: "#221a33",
  muted: "#a3a3ab",
  tone: { ok: "#78dfbe", warn: "#ffc76f", bad: "#ff9a9d", pending: "#92c6ff", muted: "#a3a3ab" },
};

const light: Palette = {
  ...neutrals,
  accent: "#6a47b8",
  onAccent: "#ffffff",
  muted: "#66666e",
  tone: { ok: "#14715a", warn: "#8a5a00", bad: "#b3262d", pending: "#1263ad", muted: "#66666e" },
};

/** The palette of the current appearance; re-renders when it changes. */
export function usePalette(): Palette {
  return useColorScheme() === "dark" ? dark : light;
}
