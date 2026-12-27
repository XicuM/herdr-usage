import { test } from "node:test";
import assert from "node:assert/strict";
import * as u from "../mods/herdr-usage/usage.js";

test("providerOf maps agent names and apps", () => {
  assert.equal(u.providerOf("claude-code"), "claude");
  assert.equal(u.providerOf("Codex"), "codex");
  assert.equal(u.providerOf("pi"), "pi");
});

test("a limit whose window has reset is shown as expired, never as 0%", () => {
  const entry = { at: Date.now(), limitsAt: Date.now(), usage: { limits: [{ label: "x", percent: 0.5, resets_at: "2000-01-01T00:00:00Z" }] } };
  const limits = u.shown(entry, "claude").limits;
  assert.equal(limits.length, 1);
  assert.equal(limits[0].expired, true);
  assert.equal(u.highestPercent(limits), null);
});

test("short labels for the status bar", () => {
  assert.deepEqual(["Session (5-hour)", "Weekly (7-day)", "Monthly", "5-hour window", "90-minute window", "Gemini Pro"].map(u.shortLabel),
    ["5h", "7d", "30d", "5h", "90m", "Gemini Pro"]);
});

test("formatting as herdr-mobile does", () => {
  assert.equal(u.formatTokens(1234), "1.2k");
  assert.equal(u.formatTokens(999), "999");
  assert.equal(u.resetsIn(new Date(Date.now() + (2 * 60 + 13) * 60_000 + 30_000).toISOString()), "in 2h 13m");
  assert.equal(u.tone(0.95), "blocked");
  assert.equal(u.tone(0.8), "working");
  assert.equal(u.tone(0.1), "done");
  assert.equal(u.highestPercent([{ percent: 0.2 }, { percent: 0.6 }]), 0.6);
});

test("providerOf covers every agent usage.rs did", () => {
  assert.deepEqual(["agy", "gemini", "grok", "opencode", "github-copilot", "cursor-agent", "openrouter", "deepseek", "amp", "amp-x", "ample"].map(u.providerOf),
    ["antigravity", "antigravity", "grok", "opencode", "copilot", "cursor", "openrouter", "deepseek", "amp", "amp", null]);
});

test("pace compares the share used with the share of the window gone", () => {
  const now = Date.parse("2026-11-20T10:00:00Z");
  const limit = { percent: 0.8, duration_s: 5 * 3600, resets_at: "2026-11-20T11:40:00Z" };
  const p = u.pace(limit, now);
  assert.equal(Math.round(p.elapsed * 100), 67);
  assert.equal(Math.round(p.left * 100), 33);
  assert.equal(p.verdict, "ahead");
  assert.match(u.paceText(limit, now), /33% of the window left/);
  assert.equal(u.pace({ percent: 0.1, label: "Monthly", resets_at: "2026-12-01T00:00:00Z" }, now), null);
  assert.equal(u.durationOf({ label: "Weekly · Opus" }), 604800);
});

test("popup labels, and Antigravity's Claude and GPT tiers as one row", () => {
  assert.deepEqual(["Session (5-hour)", "5-hour", "Weekly (7-day)", "Weekly SuperGrok Limit", "Monthly", "Premium requests"].map(u.longLabel),
    ["5-hour", "5-hour", "Weekly", "Weekly", "Monthly", "Premium requests"]);
  assert.equal(u.otherModels([]), null);
  assert.deepEqual(u.otherModels([
    { label: "Claude and GPT models 5h", percent: 0.2, resets_at: "a", primary: false },
    { label: "Claude and GPT models Weekly Limit Remaining", percent: 0.1, resets_at: "b", primary: false },
  ]), { label: "Claude & GPT", percent: 0.2, resets_at: "a", detail: "5h 80% · 7d 90%" });
});

test("an old or failed reading is dimmed, with its last numbers", () => {
  const limits = [{ label: "Session (5-hour)", percent: 0.25, resets_at: "2999-01-01T00:00:00Z" }];
  const entry = { at: 2_000_000, limitsAt: 1_000_000, usage: { limits } };
  assert.equal(u.shown(entry, "claude", 1_000_000 + u.STALE - 1).stale, false);
  assert.equal(u.shown(entry, "claude", 1_000_000 + u.STALE).stale, true);
  assert.equal(u.shown({ ...entry, failed: true }, "claude", 1_000_000).failed, true);
  assert.equal(u.shown({ at: 1, usage: null }, "claude"), null);
});

test("the bar leaves out extra usage and secondary tiers", () => {
  const limits = [{ label: "5-hour", percent: 0.1 }, { label: "Extra usage", percent: 0.2, bar: false }, { label: "Other", percent: 0, primary: false }];
  assert.deepEqual(u.onBar(limits).map((l) => l.label), ["5-hour"]);
  assert.deepEqual(u.primary(limits).map((l) => l.label), ["5-hour", "Extra usage"]);
});

test("money and weekdays", () => {
  assert.deepEqual([93.4, 4.84, 0.333, 2.01].map(u.money), ["$93", "$4.8", "$0.33", "$2"]);
  assert.equal(u.weekday("2026-12-27"), "Sun");
});
