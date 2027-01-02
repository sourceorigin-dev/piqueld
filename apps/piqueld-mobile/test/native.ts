import { readFileSync } from "node:fs";
import { URL } from "node:url";
import { registerHooks } from "node:module";
import { createElement, useEffect, type ComponentType } from "react";
import ts from "typescript";

import { Profiles } from "../src/profiles.ts";
import { sample } from "../src/sample.ts";

interface AlertButton {
  text: string;
  onPress?: () => void;
}

export const screen = {
  item: "",
  data: undefined as unknown,
  title: "",
  buttons: [] as AlertButton[],
  back: undefined as (() => void) | undefined,
  closed: false,
  focused: true,
  writes: [] as string[],
  retention: "",
  validation: false,
};

const account = { username: "test", id: "1" };
const grants = [{ permission: "admin" }] as const;
const storage = new Map<string, string>();
export const profiles: Profiles = new Profiles(
  {
    getItem: (key) => storage.get(key) ?? null,
    setItem: (key, value) => {
      storage.set(key, value);
    },
  },
  async (request) => {
    const reply = (data: unknown) => Response.json(data);
    if (request.url.endsWith("/me")) return reply({ user: account, grants });
    if (request.url.endsWith("/applications"))
      return reply({ data: { items: profile.applications } });
    if (request.method === "GET") return reply({ data: screen.data });
    screen.writes.push(request.method);
    if (request.url.endsWith("/settings/retention.event_days"))
      screen.retention = await request.text();
    if (screen.validation)
      return Response.json(
        { code: "invalid", request_id: "1", message: "Choose a longer retention period." },
        { status: 422 },
      );
    return reply({ data: { key: screen.item, value: 45, label: "History" } });
  },
);

export const profile = {
  ...profiles.add({ origin: "https://example.test", account, token: "fixture" }),
  applications: [...sample.applications],
  grants: [...grants],
};

export const Alert = {
  alert(title: string, _: string, buttons: AlertButton[] = []) {
    screen.title = title;
    screen.buttons = buttons;
  },
};
export const router = {
  back: () => {
    screen.closed = true;
  },
};
export function usePreventRemove(
  dirty: boolean,
  blocked: (action: { repeat: () => void }) => void,
) {
  screen.back = dirty
    ? () => {
        blocked({ repeat: router.back });
      }
    : undefined;
  return () => {
    screen.back = undefined;
  };
}
export function useFocusEffect(effect: () => () => void) {
  const { focused } = screen;
  useEffect(() => (focused ? effect() : undefined), [effect, focused]);
}
export const useOpenProfile = () => ({});
export const useLive = () => ({ data: screen.data, error: null });
export const useLocalSearchParams = () => ({ item: screen.item });
export const usePathname = () => "/";
export const uuid = { v4: () => "request" };
export const Keyboard = { dismiss: () => undefined };
export const toast = () => undefined;
export const Stack = { Screen: "screen" };
export const Row = "row",
  Modal = "modal",
  Screen = "screen",
  Input = "input",
  Button = "button",
  Section = "section",
  Toggle = "toggle",
  Empty = "empty",
  Menu = "menu",
  Field = "field",
  HeaderItems = "header",
  Headline = "headline",
  Loading = "loading",
  ReadFailed = "failed";
export const size = String;

export function ProfileScreen({
  content,
}: {
  content: ComponentType<{ profile: typeof profile }>;
}) {
  return createElement(content, { profile });
}

/** Load mobile screens in the Node test runner with native controls replaced by host elements. */
registerHooks({
  resolve(name, context, next) {
    if (
      ["expo", "expo-router", "react-native"].includes(name) ||
      /\/(ui|toast|profileScreen|filters|header)\.tsx$/.test(name)
    )
      return { shortCircuit: true, url: import.meta.url };
    return next(
      name.startsWith("@/") ? new URL("../src/" + name.slice(2), import.meta.url).href : name,
      context,
    );
  },
  load(url, context, next) {
    if (!url.endsWith(".tsx")) return next(url, context);
    const { outputText } = ts.transpileModule(readFileSync(new URL(url), "utf8"), {
      compilerOptions: {
        jsx: ts.JsxEmit.ReactJSX,
        target: ts.ScriptTarget.ESNext,
        module: ts.ModuleKind.ESNext,
      },
    });
    return { shortCircuit: true, format: "module", source: outputText };
  },
});
