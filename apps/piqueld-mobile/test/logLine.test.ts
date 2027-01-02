import assert from "node:assert/strict";
import test from "node:test";

import { parseLine } from "../src/logLine.ts";

const at = "2027-01-01";
const cases: [line: string, stderr: boolean, shown: ReturnType<typeof parseLine>][] = [
  [`${at}T12:58:01.104233Z  INFO shop: listening`, false, { text: "shop: listening" }],
  [`${at}T12:58:01Z ERROR shop: refused`, false, { text: "shop: refused", tone: "bad" }],
  [`${at} 12:58:02.331 UTC [27] LOG:  starting: time`, true, { text: "[27] starting: time" }],
  [`${at} 12:58:02,331 - app - ERROR - no`, true, { text: "- app - ERROR - no", tone: "bad" }],
  ["2027/01/01 12:58:10 [error] 31#31: no", true, { text: "31#31: no", tone: "bad" }],
  [
    '{"level":40,"time":1,"msg":"slow","ms":812,"err":{"code":"E"}}',
    false,
    { text: "slow", tone: "warn", fields: 'ms=812 err={"code":"E"}' },
  ],
  [
    '{"timestamp":"x","level":"DEBUG","fields":{"message":"miss","key":"a"},"target":"cart"}',
    false,
    { text: "miss", tone: "muted", fields: "target=cart key=a" },
  ],
  ['time="x" level=info msg="a \\"b\\"" n=1', true, { text: 'a "b"', fields: "n=1" }],
  ["ValueError: invalid literal", true, { text: "ValueError: invalid literal", tone: "bad" }],
  ["Compiling errors v1.0", true, { text: "Compiling errors v1.0" }],
  ["error[E0308]: mismatched", false, { text: "error[E0308]: mismatched", tone: "bad" }],
  [
    `10.0.0.4 - - [01/Jan/2027:12:58:10 +0000] "GET /a?b=c HTTP/1.1" 502 16 "-" "curl"`,
    false,
    { text: "GET /a?b=c 502", tone: "bad", fields: '10.0.0.4 16 "-" "curl"' },
  ],
  [
    'WARN cart: slow query took_ms=812 on="a b"',
    false,
    { text: "cart: slow query", tone: "warn", fields: 'took_ms=812 on="a b"' },
  ],
  ["let a = b=c d", false, { text: "let a = b=c d" }],
  ["GET /info 200", false, { text: "GET /info 200" }],
  ["Info", false, { text: "Info" }],
  ["{broken", false, { text: "{broken" }],
  ["a=1", false, { text: "a=1" }],
];

await test("log lines show their text, level and values", () => {
  for (const [line, stderr, shown] of cases)
    assert.deepEqual(parseLine(line, { stderr, dated: true }), shown, line);
  const undated = { stderr: false, dated: false };
  assert.deepEqual(
    parseLine(
      "10%\r\u001b[32m 99%\u001b[0m \u001b]8;;https://a.test\u0007link\u001b]8;;\u0007\r",
      undated,
    ),
    { text: " 99% link" },
  );
  assert.deepEqual(parseLine("12:58:01 done", undated), { text: "12:58:01 done" });
});
