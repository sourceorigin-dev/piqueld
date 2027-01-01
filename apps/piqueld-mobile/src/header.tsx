import { router, Stack } from "expo-router";
import { Alert, Share } from "react-native";

import { dashboard } from "./deployments.ts";
import type { ViewProfile } from "./profileScreen.tsx";
import type { IconName } from "./ui.tsx";

/** Something a header button or its menu does. */
export interface Action {
  title: string;
  icon?: IconName;
  /** A second line in the menu. */
  detail?: string;
  destructive?: boolean;
  disabled?: boolean;
  /** Shows a tick, for the chosen one of several options. */
  on?: boolean;
  run: () => void;
}

/** Actions set apart from the rest of a menu, or in a submenu when `title` is set. */
export interface Group {
  title?: string;
  icon?: IconName;
  group: readonly Action[];
}

/** How a form that covers the app opens: as a sheet with a button that closes it. */
export const sheet = {
  presentation: "modal" as const,
  unstable_headerLeftItems: () => [
    {
      type: "button" as const,
      label: "Close",
      accessibilityLabel: "Close",
      icon: { type: "sfSymbol" as const, name: "xmark" as const },
      onPress: router.back,
    },
  ],
};

/** A header button, which opens a menu when it has `items`. */
export type HeaderItem =
  Action | { title: string; icon: IconName; items: readonly (Action | Group | null)[] };

function action({ title, icon, detail, destructive, disabled, on, run }: Action) {
  return (
    <Stack.Toolbar.MenuAction
      key={title}
      {...(icon === undefined ? {} : { icon })}
      {...(detail === undefined ? {} : { subtitle: detail })}
      {...(on === undefined ? {} : { isOn: on })}
      destructive={destructive === true}
      disabled={disabled === true}
      onPress={run}
    >
      {title}
    </Stack.Toolbar.MenuAction>
  );
}

function item(entry: HeaderItem) {
  if (!("items" in entry))
    return (
      <Stack.Toolbar.Button
        key={entry.title}
        icon={entry.icon ?? "circle"}
        accessibilityLabel={entry.title}
        disabled={entry.disabled === true}
        onPress={entry.run}
      />
    );
  return (
    <Stack.Toolbar.Menu key={entry.title} icon={entry.icon} accessibilityLabel={entry.title}>
      {entry.items.map((row, index) => {
        if (row === null) return null;
        if (!("group" in row)) return action(row);
        return (
          <Stack.Toolbar.Menu
            key={row.title ?? index}
            inline={row.title === undefined}
            {...(row.title === undefined ? {} : { title: row.title })}
            {...(row.icon === undefined ? {} : { icon: row.icon })}
          >
            {row.group.map(action)}
          </Stack.Toolbar.Menu>
        );
      })}
    </Stack.Toolbar.Menu>
  );
}

/** The buttons at either side of this screen’s native header. Render it once per screen and side. */
export function HeaderItems({
  placement = "right",
  items,
}: {
  placement?: "left" | "right";
  items: readonly (HeaderItem | null)[];
}) {
  return (
    <Stack.Toolbar placement={placement}>
      {items.map((entry) => (entry === null ? null : item(entry)))}
    </Stack.Toolbar>
  );
}

/** Share a dashboard link to what the screen shows. Nothing for the sample installation. */
export function shareAction(
  { origin }: Pick<ViewProfile, "origin">,
  ...target: Parameters<typeof dashboard> extends [string, ...infer Rest] ? Rest : never
): Action | null {
  if (origin === undefined) return null;
  return {
    title: "Share link",
    icon: "square.and.arrow.up",
    run: () => {
      void Share.share({ url: dashboard(origin, ...target) }).catch(() => {
        Alert.alert("Couldn’t share the link", "Try again from this screen.");
      });
    },
  };
}
