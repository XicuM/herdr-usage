// main.js as Herdr runs it, with a stand-in for its UI library that keeps only the text drawn, and for the
// herdr-usage program.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { registerHooks } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";

const home = mkdtempSync(join(tmpdir(), "herdr-usage-mod-"));
test.after(() => rmSync(home, { recursive: true }));
const state = {};
let props = null;

/** An element whose every method chains: its text is its children's. */
const element = () => {
  const texts = [];
  const add = (x) => (x == null || x === false ? null : texts.push(typeof x === "object" ? x.texts() : String(x)));
  const el = new Proxy({}, { get: (_, key) => (...args) => {
    if (key === "texts") return texts.join(" ");
    if (key === "child") add(args[0]);
    if (key === "children") args[0].forEach(add);
    if (key === "when" && args[0]) args[1](el);
    return el;
  } });
  return el;
};
globalThis.stub = {
  View: class {}, div: element, image: element, svg: element, v_flex: element, h_flex: element,
  agents: () => [{ app: "claude-code" }],
  knownAgents: async () => [{ key: "claude", name: "Claude Code", installed: true }],
  exec: (cmd, args, { timeout }) => new Promise((done) => execFile(cmd, args, { timeout, env: { HOME: home, PATH: "/usr/bin:/bin" } },
    (e, stdout, stderr) => done({ code: e ? e.code : 0, stdout, stderr }))),
  shared: (key) => state[key], setShared: (key, value) => (state[key] = value),
  settings: () => ({}), theme: () => ({}), openOverlay() {}, props: () => props, checking: () => false, run() {},
};
registerHooks({
  resolve: (name, context, next) => (["herdr", "gpui-kit", "gpui-base"].includes(name) ? { url: `stub:${name}`, shortCircuit: true } : next(name, context)),
  load: (url, context, next) => (url.startsWith("stub:")
    ? { format: "module", shortCircuit: true, source: Object.keys(globalThis.stub).map((k) => `export const ${k} = globalThis.stub.${k};`).join("\n") }
    : next(url, context)),
});
const { default: Usage } = await import("../mods/herdr-usage/main.js");

/** Opens a view and waits for what it started. */
async function open(as) {
  props = as;
  const started = [];
  const view = new Usage();
  view.init(null, { spawn: (f) => started.push(f()), notify() {}, timer: { every() {} } });
  await Promise.all(started);
  return view.render().texts();
}
const install = (script) => {
  mkdirSync(join(home, ".local/bin"), { recursive: true });
  writeFileSync(join(home, ".local/bin/herdr-usage"), `#!/bin/sh\necho "$@" >> "$HOME/asked"\n${script}\n`);
  chmodSync(join(home, ".local/bin/herdr-usage"), 0o755);
};
const days = Array.from({ length: 7 }, (_, i) => ({ d: `2026-11-1${i}`, tokens: 1000, usd: 2, prompts: 1, pct: null }));
const week = { days, usd: 14, parts: { input: 1, write: 2, read: 3, out: 8, recorded: 0 }, unpriced: { calls: 0, tokens: 0 }, agg: false,
  long: { usd: 7, calls: 3 }, miss: { usd: 1, idle: 1, rewritten: 0 }, tool: { usd: 2, top: [{ name: "Bash", usd: 2 }] },
  sessions: [{ project: "app", day: "2026-11-16", turns: 4, tokens: 900, usd: 9, context: 40_000, compactions: 1 }] };

test("without the program, the bar and the popup say so", async () => {
  assert.match(await open(null), /Claude !/);
  assert.equal(state["herdr-usage.v1"].claude.error, "the herdr-usage program isn't installed");
  assert.match(await open({ sheet: "claude" }), /Read failed: the herdr-usage program isn't installed/);
});

test("draws the program's reading and its insights", async () => {
  for (const key in state) delete state[key];
  const now = Date.now();
  const usage = { tier_label: "Max", limits: [{ label: "Session (5-hour)", percent: 0.25, resets_at: "2999-01-01T00:00:00Z" }], today_tokens: 5 };
  install(`case $1 in
    read) echo '${JSON.stringify({ claude: { at: now, limitsAt: now, failed: false, usage } })}' ;;
    insights) echo '${JSON.stringify({ at: now, data: week })}' ;;
  esac`);
  assert.match(await open(null), /5h 75%/);
  const popup = await open({ sheet: "claude" });
  for (const text of ["· Max", "updated just now", "5-hour", "$14 at API prices", "Bash $2", "1 compaction"]) assert.ok(popup.includes(text), `${text} in ${popup}`);
  assert.deepEqual(readFileSync(join(home, "asked"), "utf8").trim().split("\n"), ["read claude --json", "insights claude"]);
});

test("a failing program leaves the last numbers up, and why", async () => {
  install("echo 'herdr-usage: disk full' >&2; exit 2");
  state["herdr-usage.v1"].claude.at = 0;
  assert.match(await open(null), /! 5h 75%/);
  assert.match(await open({ sheet: "claude" }), /herdr-usage: disk full.*75%/);
});
