import assert from "node:assert/strict";
import { test } from "node:test";
import { setImmediate as settled } from "node:timers/promises";
import { act, createElement, type ReactElement } from "react";
import { create } from "react-test-renderer";

import { screen, profile } from "./native.ts";
import { sampleManifest } from "../src/sample.ts";

const { DraftScreen } = await import("../src/drafts.tsx");
const { Manifest, sampleSaved } = await import("../src/manifest.tsx");
const { default: Settings } =
  await import("../src/app/profiles/[profile]/(home,apps,activity,server)/settings.tsx");

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });

function handler(value: unknown): asserts value is (...args: string[]) => void {
  assert.equal(typeof value, "function");
}

async function render(form: () => ReactElement) {
  screen.writes.length = 0;
  screen.closed = false;
  const tree = () => createElement(DraftScreen, { children: form() });
  /* eslint-disable-next-line @typescript-eslint/no-deprecated -- Node needs a renderer without a browser or native host. */
  const view = await act(() => create(tree()));
  function field(label: string): { value: string; onChangeText: (text: string) => void } {
    const { value, onChangeText }: Record<string, unknown> = view.root.find(
      (node) => node.type === "input" && node.props.label === label,
    ).props;
    assert.ok(typeof value === "string");
    handler(onChangeText);
    return { value, onChangeText };
  }
  return {
    field,
    shows: (props: Record<string, string>) => view.root.findAllByProps(props).length > 0,
    refresh: () =>
      step(() => {
        view.update(tree());
      }),
    edit: (label: string, value: string) =>
      step(() => {
        field(label).onChangeText(value);
      }),
    press: (title: string) =>
      step(() => {
        const { disabled, onPress }: Record<string, unknown> = view.root.findByProps({
          title,
        }).props;
        assert.equal(disabled, false);
        handler(onPress);
        onPress();
      }),
    close: () =>
      step(() => {
        view.unmount();
      }),
  };
}

function choose(text: string) {
  return step(() => {
    const button = screen.buttons.find((item) => item.text === text);
    assert.ok(button !== undefined);
    button.onPress?.();
  });
}

function step(action: () => void) {
  return act(async () => {
    action();
    await settled();
  });
}

await test("a refreshed service keeps unsaved replicas on their reviewed revision until discard", async () => {
  const [app] = profile.applications;
  assert.ok(app !== undefined);
  let application = app;
  screen.item = "web";
  screen.data = sampleSaved(app, sampleManifest(app));
  const form = await render(() => createElement(Manifest, { profile, application }));
  await form.edit("Copies to run", "17");
  screen.focused = false;
  screen.data = undefined;
  await form.refresh();
  assert.equal(form.field("Copies to run").value, "17");
  const concurrent = { ...app, generation: app.generation + 1 };
  screen.data = sampleSaved(concurrent, sampleManifest(concurrent));
  screen.focused = true;
  await form.refresh();
  assert.ok(form.shows({ title: "The manifest changed" }));
  application = concurrent;
  profile.applications[0] = application;
  await form.refresh();
  assert.ok(form.shows({ title: "The manifest changed" }));
  await form.press("Save replicas");
  await choose("Save");
  assert.equal(screen.title, "Couldn’t confirm the change");
  assert.equal(screen.writes.length, 0);
  assert.equal(form.field("Copies to run").value, "17");
  screen.back?.();
  await choose("Keep editing");
  assert.equal(form.field("Copies to run").value, "17");
  screen.back?.();
  await choose("Discard");
  assert.ok(screen.closed);
  assert.notEqual(form.field("Copies to run").value, "17");
  assert.equal(screen.back, undefined);
  await form.close();
  profile.applications[0] = app;
});

await test("a privileged setting survives validation and refresh until an explicit save", async () => {
  screen.item = "retention.event_days";
  const setting = {
    key: screen.item,
    label: "History",
    value: 30,
    default: 90,
    kind: { type: "integer", minimum: 1 },
    editable: true,
    source: "changed",
  };
  screen.data = [setting];
  const form = await render(() => createElement(Settings));
  await form.edit("Value", "12");
  screen.validation = true;
  await form.press("Save");
  await choose("Save");
  assert.equal(screen.title, "Couldn’t confirm the change");
  screen.data = [{ ...setting, value: 60 }];
  await form.refresh();
  assert.ok(form.shows({ title: "The setting changed" }));
  assert.ok(form.shows({ detail: "Choose a longer retention period." }));
  assert.equal(form.field("Value").value, "12");
  screen.data = [setting];
  await form.refresh();
  assert.equal(screen.writes.length, 1);
  screen.validation = false;
  await form.edit("Value", "45");
  await form.press("Save");
  await choose("Save");
  assert.deepEqual(screen.writes, ["PUT", "PUT"]);
  assert.equal(screen.retention, '{"value":45}');
  assert.ok(!form.shows({ title: "Couldn’t save" }));
  assert.equal(screen.back, undefined);
  await form.close();
});
