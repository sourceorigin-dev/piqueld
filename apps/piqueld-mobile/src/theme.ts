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
  /** Primary text. */
  ink: ColorValue;
  /** Secondary text. */
  muted: ColorValue;
  /** Hairlines between rows, and the highlight of a pressed row. */
  line: ColorValue;
  /** The navigation theme's primary colour, which tints the header's buttons on iOS. */
  accent: string;
  /** Each tone's text colour. */
  tone: Record<Tone, ColorValue>;
}

/** The neutrals iOS draws grouped lists with, in either appearance. */
const neutrals = {
  page: PlatformColor("systemGroupedBackground"),
  surface: PlatformColor("secondarySystemGroupedBackground"),
  ink: PlatformColor("label"),
  muted: PlatformColor("secondaryLabel"),
  line: PlatformColor("separator"),
};

const dark: Palette = {
  ...neutrals,
  accent: "#bfaaff",
  tone: { ok: "#78dfbe", warn: "#ffcd85", bad: "#ffa4a6", pending: "#b1a9c4", muted: "#a4aec1" },
};

const light: Palette = {
  ...neutrals,
  accent: "#704ac6",
  tone: { ok: "#17775c", warn: "#8a5a00", bad: "#b3262d", pending: "#6b6384", muted: "#5b6477" },
};

/** The palette of the current appearance; re-renders when it changes. */
export function usePalette(): Palette {
  return useColorScheme() === "dark" ? dark : light;
}
