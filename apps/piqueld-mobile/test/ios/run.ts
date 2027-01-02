import { execFileSync, spawn } from "node:child_process";
import {
  appendFileSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";

class Failure extends Error {}

/** Only messages created by the runner may describe failures in the public report. */
function check(condition: boolean, message: string): asserts condition {
  if (!condition) throw new Failure(message);
}

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function entries(value: unknown): unknown[] {
  check(Array.isArray(value), "Unexpected Xcode attachment manifest");
  return value;
}

interface Fixture {
  caFiles: string[];
  environment: Record<string, string>;
  close(): Promise<void>;
}

function hasFixture(value: unknown): value is { startFixture(suite: string): Promise<Fixture> } {
  return record(value) && typeof value.startFixture === "function";
}

const root = resolve("../..");
const started = Date.now();
const reports = join(root, "target/ios-report");
mkdirSync(reports, { recursive: true });
const report = mkdtempSync(join(reports, "run-"));

function log(message: string) {
  const line = `[${String(Math.round((Date.now() - started) / 1000))}s] ${message}`;
  console.log(line);
  appendFileSync(join(report, "run.log"), line + "\n");
}

function output(command: string, ...args: string[]) {
  try {
    return execFileSync(command, args, { encoding: "utf8", stdio: "pipe" }).trim();
  } catch (cause) {
    const operation = command === "xcrun" ? args.slice(0, 2).join(" ") : command;
    throw new Failure(`${operation} failed`, { cause });
  }
}

const suites = readdirSync(import.meta.dirname)
  .filter((name) => /^[A-Za-z0-9]+Tests\.swift$/.test(name))
  .map((name) => basename(name, ".swift"));
const selection = process.argv[2] ?? "";
const selected = selection === "" ? suites : [selection];
const live = (name: string) => ["LifecycleTests", "WritesTests"].includes(name);
const revision = output("git", "describe", "--always", "--exclude=*", "--abbrev=12", "--dirty");
const work = mkdtempSync(join(tmpdir(), "piqueld-ios-"));
const app = join(work, "apps/piqueld-mobile");
const target = "PiqueldUITests";
const build = [
  "-workspace",
  "ios/piqueld.xcworkspace",
  "-scheme",
  target,
  "-configuration",
  "Release",
  "-sdk",
  "iphonesimulator",
  "-derivedDataPath",
  "ios/build",
];

/** Copy only workspace inputs. Expo and CocoaPods can rewrite the entire copy. */
function stage() {
  const files = output(
    "git",
    "-C",
    root,
    "ls-files",
    "-z",
    "--cached",
    "--others",
    "--exclude-standard",
    "--",
    "package.json",
    "pnpm-*.yaml",
    "tsconfig*.json",
    "apps/piqueld-mobile",
    "packages/piqueld-client",
    "tests/playwright/package.json",
  );
  for (const file of files.split("\0")) {
    if (file === "" || basename(file).startsWith(".env") || !existsSync(join(root, file))) continue;
    const dest = join(work, file);
    mkdirSync(dirname(dest), { recursive: true });
    copyFileSync(join(root, file), dest);
  }
}

/** Keep raw build and test output private. Report only source locations and test names. */
async function run(command: string, args: string[], env: Record<string, string> = {}, cwd = app) {
  const child = spawn(command, args, {
    cwd,
    env: { ...process.env, ...env, CI: "1", EXPO_NO_DOTENV: "1" },
  });
  const diagnostics = new Set<string>();
  for (const stream of [child.stdout, child.stderr]) {
    stream.on("data", (data: Buffer) => {
      const text = data.toString();
      if (process.env.GITHUB_ACTIONS !== "true") process.stdout.write(text);
      for (const [location] of text.matchAll(
        /[\w.-]+\.(?:swift|mm?|tsx?):\d+(?::\d+)?(?=: error:)/g,
      ))
        diagnostics.add(`Error at ${location}`);
      if (text.includes("PluginError:")) diagnostics.add("Check the Expo plugins in app.json");
      if (text.includes("No such module") || text.includes("no such module"))
        diagnostics.add("Missing native module. Check Expo autolinking and CocoaPods");
    });
  }
  const code = await new Promise<number | null>((accept, reject) => {
    child.on("error", reject);
    child.on("close", accept);
  });
  if (code !== 0) {
    for (const diagnostic of diagnostics) log(diagnostic);
    throw new Failure(`${command} exited with ${String(code)}`);
  }
}

async function compile() {
  log("Stage app and install locked packages");
  stage();
  await run("pnpm", ["install", "--frozen-lockfile", "--ignore-scripts"]);
  log("Generate the Expo project");
  await run("pnpm", ["exec", "expo", "prebuild", "--platform", "ios", "--no-install"]);
  appendFileSync(
    join(app, "ios/Podfile"),
    "\npost_integrate do |_|\n  Dir.chdir(__dir__) { require_relative '../test/ios/project' }\nend\n",
  );
  log("Integrate native dependencies and UI tests");
  await run("pod", ["install", "--project-directory=ios"]);
  log("Build Release for iOS Simulator");
  await run(
    "xcodebuild",
    [
      ...build,
      "-destination",
      "generic/platform=iOS Simulator",
      "-jobs",
      "3",
      "DEVELOPMENT_TEAM=",
      "CODE_SIGN_IDENTITY=-",
      "ARCHS=" + output("uname", "-m"),
      "SWIFT_ACTIVE_COMPILATION_CONDITIONS=$(inherited) PIQUELD_UI_TESTS",
      "build-for-testing",
    ],
    { EXPO_PUBLIC_PIQUELD_REVISION: revision },
  );
  const bundle = join(
    app,
    "ios/build/Build/Products/Release-iphonesimulator/piqueld.app/main.jsbundle",
  );
  if (!existsSync(bundle) || statSync(bundle).size === 0)
    throw new Failure("Missing Release bundle");
}

function sim(...args: string[]) {
  return output("xcrun", "simctl", ...args);
}

function screenshot(result: string) {
  const dir = join(work, "attachments");
  output("xcrun", "xcresulttool", "export", "attachments", "--path", result, "--output-path", dir);
  const manifest: unknown = JSON.parse(readFileSync(join(dir, "manifest.json"), "utf8"));
  for (const test of entries(manifest)) {
    if (!record(test)) continue;
    for (const item of entries(test.attachments)) {
      if (
        !record(item) ||
        typeof item.suggestedHumanReadableName !== "string" ||
        !item.suggestedHumanReadableName.startsWith("sample-failure") ||
        typeof item.exportedFileName !== "string"
      )
        continue;
      copyFileSync(join(dir, basename(item.exportedFileName)), join(report, "sample.png"));
      return;
    }
  }
  log("No sample screenshot was attached");
}

async function exercise(suite: string, udid: string, fixture?: Fixture) {
  const env: Record<string, string> = { TEST_RUNNER_PIQUELD_REVISION: revision };
  if (fixture !== undefined) {
    for (const file of fixture.caFiles) sim("keychain", udid, "add-root-cert", file);
    for (const [key, value] of Object.entries(fixture.environment))
      env["TEST_RUNNER_" + key] = value;
  }
  const result = join(work, suite + ".xcresult");
  try {
    await run(
      "xcodebuild",
      [
        ...build,
        "-destination",
        "platform=iOS Simulator,id=" + udid,
        "-parallel-testing-enabled",
        "NO",
        "-only-testing:" + target + "/" + suite,
        "-resultBundlePath",
        result,
        "test-without-building",
      ],
      env,
    );
    const summary: unknown = JSON.parse(
      output("xcrun", "xcresulttool", "get", "test-results", "summary", "--path", result),
    );
    check(
      record(summary) &&
        typeof summary.passedTests === "number" &&
        summary.passedTests > 0 &&
        summary.passedTests === summary.totalTestCount &&
        summary.skippedTests === 0,
      "Missing, failed or skipped tests",
    );
    if (
      ["SampleTests", "SampleRecoveryTests", "ApplicationEventsTests", "WebhookTests"].includes(
        suite,
      )
    ) {
      const container = sim("get_app_container", udid, "dev.piqueld.mobile", "data");
      const audit = join(container, "Documents/sample-network");
      if (!existsSync(audit) || readFileSync(audit, "utf8") !== "armed")
        throw new Failure("Sample attempted a request or the network observer did not start");
    }
    log(`${suite} passed (${String(summary.passedTests)} tests)`);
  } catch (error) {
    if (!live(suite) && existsSync(result)) {
      try {
        screenshot(result);
      } catch (diagnostic) {
        log("Could not export the sample screenshot");
        if (process.env.GITHUB_ACTIONS !== "true") console.error(diagnostic);
      }
    }
    throw error;
  }
}

async function test(suite: string) {
  const model = suite === "AccessibilityTests" ? "iPhone-SE-3rd-generation" : "iPhone-16";
  log(`Run ${suite} on ${model}`);
  const udid = sim("create", "piqueld-" + suite, "com.apple.CoreSimulator.SimDeviceType." + model);
  try {
    sim("bootstatus", udid, "-b");
    const devices = sim("list", "devices").split("\n");
    const index = devices.findIndex((line) => line.includes(udid));
    check(index > 0, "New simulator is missing from the device list");
    const runtime = devices.slice(0, index).findLast((line) => /^-- iOS [\d.]+ --$/.test(line));
    check(runtime !== undefined, "Cannot identify the simulator runtime");
    log(runtime);
    let fixture: Fixture | undefined;
    if (live(suite)) {
      const path = "./fixture.ts";
      const module: unknown = await import(path);
      check(hasFixture(module), "Missing startFixture in fixture.ts");
      fixture = await module.startFixture(suite);
    }
    try {
      await exercise(suite, udid, fixture);
    } finally {
      await fixture?.close();
    }
  } finally {
    sim("delete", udid);
  }
}

try {
  if (!suites.includes("SampleTests") || !selected.every((suite) => suites.includes(suite)))
    throw new Failure("Missing SampleTests or unknown suite");
  if (process.platform !== "darwin")
    throw new Failure("Requires macOS with Xcode and an iOS runtime");
  log(`Revision ${revision}, Node ${process.version}, CocoaPods ${output("pod", "--version")}`);
  log(output("xcodebuild", "-version"));
  await compile();
  if (selected.some(live)) {
    log("Build disposable daemon fixture");
    await run("just", ["mobile", "build-fixture"], {}, root);
  }
  for (const suite of selected) await test(suite);
  log("Complete");
} catch (error) {
  if (error instanceof Failure) log(error.message);
  log(
    "Failed. Reproduce with just mobile test-ios " + (suites.includes(selection) ? selection : ""),
  );
  if (process.env.GITHUB_ACTIONS !== "true") throw error;
  process.exitCode = 1;
} finally {
  rmSync(work, { recursive: true, force: true });
}
