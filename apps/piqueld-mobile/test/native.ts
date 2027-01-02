import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { URL } from "node:url";
import { registerHooks } from "node:module";
import { setImmediate as settled } from "node:timers/promises";
import {
  act,
  createElement,
  useEffect,
  useSyncExternalStore,
  type ComponentType,
  type ReactElement,
} from "react";
import { create } from "react-test-renderer";
import ts from "typescript";

import { Profiles } from "../src/profiles.ts";
import { sample } from "../src/sample.ts";

interface AlertButton {
  text: string;
  onPress?: () => void;
}

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });

export function mount(element: ReactElement) {
  /* eslint-disable-next-line @typescript-eslint/no-deprecated -- Node needs a renderer without a browser or native host. */
  return act(() => create(element));
}

export function choose(text: string) {
  return step(() => {
    const button = screen.buttons.find((item) => item.text === text);
    assert.ok(button !== undefined);
    button.onPress?.();
  });
}

export function step(action: () => void) {
  return act(async () => {
    action();
    await settled();
  });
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
  routes: [] as unknown[],
  content: null as ReactElement | null,
  response: null as ReturnType<typeof notification> | null,
  unlock: Promise.withResolvers<undefined>(),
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
    if (request.url.endsWith("/phone-alerts") && request.method === "PUT")
      return Response.json({ available: true, profile: "alert-key" });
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
  dismissTo: (path: string) => screen.routes.push(path),
  push: (route: unknown) => screen.routes.push(route),
  back: () => {
    screen.closed = true;
  },
};
export function changeProfile(change: () => void) {
  change();
}

export function notification(identifier: string, profile: string) {
  return { notification: { request: { identifier, content: { data: { profile } } } } };
}
const events = new EventTarget();
function subscribe(event: string, listener: () => void) {
  events.addEventListener(event, listener);
  return () => {
    events.removeEventListener(event, listener);
  };
}

function subscribeResponse(listener: () => void) {
  return subscribe("response", listener);
}
export function useLastNotificationResponse() {
  return useSyncExternalStore(subscribeResponse, () => screen.response);
}
export function respond(value: typeof screen.response) {
  screen.response = value;
  events.dispatchEvent(new Event("response"));
}
export function clearLastNotificationResponse() {
  respond(null);
}

export const requireNativeModule = () => ({ whenUnlocked: () => screen.unlock.promise });
export const AppState = {
  currentState: "background",
  addEventListener(event: string, listener: () => void) {
    return { remove: subscribe(event, listener) };
  },
  change(value: "active" | "background") {
    this.currentState = value;
    events.dispatchEvent(new Event("change"));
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
export function reportFailure(error: unknown): never {
  throw error;
}
export const Stack = Object.assign(() => screen.content, { Screen: "screen" });
export const ThemeProvider = "theme",
  StatusBar = "status",
  ToastHost = "toast";
export const DarkTheme = {},
  DefaultTheme = {},
  sheet = {};
export const PlatformColor = String;
export const useColorScheme = () => "light";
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
      ["expo", "expo-router", "expo-notifications", "expo-status-bar", "react-native"].includes(
        name,
      ) ||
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
