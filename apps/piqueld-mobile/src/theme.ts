/**
 * The app's colours, in a light and a dark palette that follow the system
 * appearance. The dark palette is the dashboard's; on iOS, the neutrals are
 * the system's semantic colours, so they also follow its contrast settings.
 */

import { Platform, PlatformColor, useColorScheme, type ColorValue } from "react-native";

/** How a status reads: its colour, and nothing that relies on colour alone. */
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
  /** Hairlines between rows. */
  line: ColorValue;
  /** Links, the header's buttons and the selected state. */
  accent: string;
  /** Each tone's text colour. */
  tone: Record<Tone, ColorValue>;
}

const dark: Palette = {
  page: "#101219",
  surface: "#181b24",
  ink: "#f2f4fb",
  muted: "#a4aec1",
  line: "#2a3040",
  accent: "#bfaaff",
  tone: { ok: "#78dfbe", warn: "#ffcd85", bad: "#ffa4a6", pending: "#b1a9c4", muted: "#a4aec1" },
};

const light: Palette = {
  page: "#f2f1f7",
  surface: "#ffffff",
  ink: "#171a23",
  muted: "#5b6477",
  line: "#dcdbe6",
  accent: "#704ac6",
  tone: { ok: "#17775c", warn: "#8a5a00", bad: "#b3262d", pending: "#6b6384", muted: "#5b6477" },
};

/** The neutrals iOS draws grouped lists with, in either appearance. */
const iosNeutrals = {
  page: PlatformColor("systemGroupedBackground"),
  surface: PlatformColor("secondarySystemGroupedBackground"),
  ink: PlatformColor("label"),
  muted: PlatformColor("secondaryLabel"),
  line: PlatformColor("separator"),
} satisfies Partial<Palette>;

/** The palette of the current appearance; re-renders when it changes. */
export function usePalette(): Palette {
  const palette = useColorScheme() === "dark" ? dark : light;
  return Platform.OS === "ios" ? { ...palette, ...iosNeutrals } : palette;
}
