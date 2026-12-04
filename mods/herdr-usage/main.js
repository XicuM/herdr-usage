// herdr-usage: for each account the running agents use, the share of each quota left, in the
// status bar ("Claude 5h 75% · 7d 19%"), and a popup with each limit, when it resets, and today's
// tokens and prompts. As herdr-mobile showed them through herdr-bridge; this reads the same
// sources itself. The logic is in usage.js.
//
// Roles: no props, the status bar groups; { sheet: <provider> }, the popup a group opens, with a tab per
// provider: the running ones, then dimmed, the other installed agents', read only when their tab is picked.
// Shared state, so every copy and every restart sees one cache and one throttle per slow source:
//   herdr-usage.v1          { [provider]: { at, usage, limitsAt } }
//   herdr-usage.live.v1     { [source]: { at, value } }   (every online source, agy and amp: asked rarely)
//   herdr-usage.reading.v1  { [provider]: startedAt }
//   herdr-usage.ran.v1      { [provider]: when an agent of it was last seen running }, to order the tabs
//   herdr-usage.history.v1  { [provider]: [[at, weekly percent, resets]] }, eight days, for the daily bars
//   herdr-usage.insights.v1 { [provider]: { at, data } }, the popup's last seven days, read again after 5 min

import { View, div, image, svg } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { agents, appHome, knownAgents, exec, home, readTextFile, shared, setShared, settings, theme, openOverlay, props, checking, run as runCommand } from "herdr";
import * as u from "./usage.js";

const KEY = "herdr-usage.v1";
const LIVE = "herdr-usage.live.v2";
const READING = "herdr-usage.reading.v1";
const RAN = "herdr-usage.ran.v1";
const HISTORY = "herdr-usage.history.v1";
const INSIGHT = "herdr-usage.insights.v1";
/** The last seven days are scanned again when the popup shows them and they're older than this. */
const INSIGHT_TTL = 5 * 60_000;
/** A read that started this long ago and never finished (the mod reloaded mid-read) no longer blocks. */
const READ_TIMEOUT = 60_000;

// Today's lines only, and of those only what's counted: a day of Claude transcripts is megabytes of tool output.
const CLAUDE_LINES = `find "$1" -maxdepth 4 -type f -name '*.jsonl' -mmin -${u.RECENT_MINUTES} -exec grep -h -F -- "$2" {} + 2>/dev/null | grep -E '"type":"(user|assistant)"' | grep -v '"type":"tool_result"'`;
// With its file name: a Codex session's tokens are its last total. Its limits may be from before today.
const CODEX_LINES = `find "$1" -maxdepth 4 -type f -name '*.jsonl' -mmin -${u.RECENT_MINUTES} -exec grep -H -E '"(token_count|user_message|task_started|turn_context)"' {} + 2>/dev/null`;
// $1 a folder, $2 the files' name, $3 what a line must hold.
const LINES = `find "$1" -maxdepth 6 -type f -name "$2" -mmin -${u.RECENT_MINUTES} -exec grep -h -F -- "$3" {} + 2>/dev/null`;
// Pi keeps its sessions for longer than a day: its messages carry their own timestamps, so read eight days.
const PI_LINES = `find "$1" -maxdepth 6 -type f -name '*.jsonl' -mtime -8 -exec grep -h -F -- '"type":"message"' {} + 2>/dev/null`;
// The newest of the given files, if written in the last 3 minutes (usage.rs's STALE): a tool no longer
// running leaves its last numbers behind.
const NEWEST = `f=$(ls -t -- "$@" 2>/dev/null | head -n 1); [ -n "$f" ] && [ -n "$(find "$f" -maxdepth 0 -type f -mmin -3)" ] && cat -- "$f"`;

// The provider of an agent: Herdr's `app` for it, else its program's key or name.
const provider = (a) => [a?.app, a?.program?.key, a?.program?.name].map(u.providerOf).find(Boolean) ?? null;
const read = (path) => readTextFile(path).catch(() => null);
const H = (path) => `${home()}/${path}`;
const run = (cmd, args, timeout = 20_000, cwd) => exec(cmd, args, { timeout, cwd }).then((r) => (r.code === 0 ? r.stdout : null)).catch(() => null);
// A helper in this mod's installed copy, since a mod's own folder isn't its working directory.
const runHelper = (name, args = [], timeout = 20_000) => run("sh", [`${appHome()}/mods/herdr-usage/helpers/${name}`, ...args], timeout);
// sh's own exit code isn't the point here (grep finding nothing is 1): only what it printed.
const lines = (script, args) => exec("sh", ["-c", script, "herdr-usage", ...args], { timeout: 20_000 })
  .then((r) => r.stdout.split("\n").filter(Boolean)).catch(() => []);
const env = async (name) => (await run("sh", ["-c", 'printf %s "$(printenv "$1")"', "herdr-usage", name])) || null;
const getJson = async (url, headers) => {
  try {
    const r = await fetch(url, { headers });
    return await r.json();
  } catch {
    return null;
  }
};
const parseJson = (text) => {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
};

/** Another tool's usage file for this provider, when one is fresh. */
async function cached(p) {
  const paths = u.CACHE_DIRS.flatMap((dir) => u.CACHE_NAMES[p].flatMap((n) => [H(`${dir}/${n}/usage.json`), H(`${dir}/${n}.json`)]));
  return parseJson((await lines(NEWEST, paths)).join("\n"));
}

/** A slow or rate-limited source's last answer, read again only after `ttl`. What it keeps is shared, and
 *  shared state persists and every mod can read it: parsed numbers only, never a token. */
async function live(name, ttl, readIt) {
  const e = shared(LIVE)?.[name];
  if (e && Date.now() - e.at < ttl) return e.value;
  // Stamped before asking: a request that never answers (fetch has no timeout) holds this source for one
  // `ttl`, instead of piling up a new one every read.
  setShared(LIVE, { ...shared(LIVE), [name]: { at: Date.now(), value: e?.value ?? null } });
  const value = (await readIt()) || null;
  setShared(LIVE, { ...shared(LIVE), [name]: { at: Date.now(), value } });
  return value;
}

async function readClaude() {
  const today = u.todayUtc();
  // Anthropic answers about one read every two minutes: its last answer stands until then.
  const l = await live("claude", u.CLAUDE_LIVE_TTL, async () => {
    // The CLI's own sign-in and its get_usage reply: scoped per-model windows, and no token read here.
    const cli = u.claudeCli(await runHelper("claude-usage.sh"));
    if (cli?.limits.length) return cli;
    const login = u.claudeLogin(await read(H(".claude/.credentials.json")));
    const resp = login && await getJson("https://api.anthropic.com/api/oauth/usage", {
      Authorization: `Bearer ${login.token}`,
      "anthropic-beta": "oauth-2025-04-20",
      Accept: "application/json",
    });
    // Null when it refused: the cached limits stand. Extra usage after the windows, when it's on.
    const limits = u.claudeLimits(resp);
    return { plan: login?.plan ?? null, limits: limits && [...limits, ...[u.claudeExtra(resp)].filter(Boolean)], reset: u.claudeReset(resp) };
  });
  const c = l?.limits ? null : u.claudeCache(await cached("claude"));
  const s = u.claudeStats(await lines(CLAUDE_LINES, [H(".claude/projects"), today]), today);
  return u.usage({ plan: l?.plan ?? c?.plan, model: s.model, limits: l?.limits ?? c?.limits ?? [], tokens: s.tokens, prompts: s.prompts, reset: l?.reset });
}

async function readCodex() {
  const entries = (await lines(CODEX_LINES, [H(".codex/sessions")])).flatMap((l) => {
    const i = l.indexOf(":{");
    return i < 0 ? [] : [{ file: l.slice(0, i), line: l.slice(i + 1) }];
  });
  const s = u.codexStats(entries, u.todayUtc());
  // Its windows as the usage endpoint gives them now, else as its logs last recorded them.
  const l = await live("codex", u.NET_TTL, async () => {
    // The CLI's own sign-in and app-server RPC: per-model window groups, and no token read here.
    const cli = u.codexRpc(await runHelper("codex-limits.sh"));
    if (cli) return cli;
    const login = u.codexLogin(await read(H(".codex/auth.json")));
    return login && u.codexLive(await getJson("https://chatgpt.com/backend-api/wham/usage", {
      Authorization: `Bearer ${login.token}`,
      "ChatGPT-Account-Id": login.account,
      "User-Agent": "codex_cli_rs",
      Accept: "application/json",
    }));
  });
  let plan = l?.plan ?? null;
  let limits = u.codexLimits(l?.windows ?? s.logLimits ?? {});
  if (!limits.length) {
    const c = u.codexCache(await cached("codex"));
    plan = plan ?? c?.plan ?? null;
    limits = c?.limits ?? [];
  }
  const credits = u.codexCredits(l?.credits ?? s.logCredits);
  if (credits) limits = [...limits, credits];
  return u.usage({ plan, model: s.model, limits, tokens: s.tokens, prompts: s.prompts, reset: l?.reset });
}

async function readAntigravity() {
  const today = u.todayUtc();
  const s = u.antigravityStats(
    await lines(LINES, [H(".gemini/antigravity-cli/brain"), "transcript.jsonl", today]),
    await lines(LINES, [H(".gemini/tmp"), "*.jsonl", today]),
    today,
  );
  // `agy` starts every MCP server it's configured with: hundreds of MB and seconds of CPU. From `/`, so no
  // project's MCP servers or instructions load with it.
  let limits = await live("agy", u.AGY_LIVE_TTL, async () =>
    u.antigravityProbe(parseJson(await run("agy", ["-p", "/usage", "--output-format", "json"], 120_000, "/"))));
  if (!limits?.length) limits = (await cached("antigravity"))?.limits ?? [];
  limits = u.tagPrimary(limits);
  if (!s.tokens && !s.prompts && !limits.length) return null;
  return u.usage({ plan: s.model ?? "Gemini 3.7 Flash", limits, tokens: s.tokens, prompts: s.prompts });
}

async function readGrok() {
  const today = u.todayUtc();
  const s = u.grokStats(await lines(LINES, [H(".grok/sessions"), "updates.jsonl", "turn_completed"]), today);
  const billing = await live("grok", u.NET_TTL, async () => {
    const login = u.grokLogin(await read(H(".grok/auth.json")));
    return login && u.grokBilling(await getJson("https://cli-chat-proxy.grok.com/v1/billing?format=credits", {
      Authorization: `Bearer ${login.key}`,
      "x-xai-token-auth": "xai-grok-cli",
      "x-userid": login.userId,
    }));
  });
  let plan = billing?.plan ?? u.grokTier(await read(H(".grok/settings_cache.json")));
  let limits = billing?.limits ?? [];
  if (!limits.length) {
    const c = u.grokCache(await cached("grok"));
    plan = plan ?? c?.plan ?? null;
    limits = c?.limits ?? [];
  }
  if (!s.tokens && !s.prompts && !limits.length && !plan && !s.model) return null;
  return u.usage({ plan: plan ?? s.model ?? "Grok", limits, tokens: s.tokens, prompts: s.prompts });
}

async function readOpencode() {
  const db = H(".local/share/opencode/opencode.db");
  let limits = await live("opencode", u.NET_TTL, async () => {
    // Read-only: sqlite3 would otherwise create an empty database where OpenCode has none.
    const authPath = await env("HERDR_USAGE_OPENCODE_GO_AUTH");
    const key = (await env("HERDR_USAGE_OPENCODE_GO_KEY")) || u.opencodeKey(
      await run("sqlite3", ["-readonly", db, "select value from credential where integration_id='opencode-go' and active=1 limit 1;"]),
      ...(authPath ? [await read(authPath)] : []),
      await read(H(".local/share/opencode/auth.json")),
      await read(H(".config/opencode/auth.json")),
      await read(H(".pi/agent/auth.json")),
    );
    // Cloudflare (error 1010) rejects a request without a User-Agent, which is what Herdr's fetch sends.
    const headers = { Authorization: `Bearer ${key}`, "User-Agent": "opencode/1.0" };
    const org = await env("HERDR_USAGE_OPENCODE_GO_ORG");
    if (org) headers["x-opencode-org-id"] = org;
    return key && u.opencodeLimits((await getJson("https://opencode.ai/zen/go/v1/usage", headers))?.usage);
  }) ?? [];
  // ai-usagebar keeps this same reply, under `response`, for its own display.
  if (!limits.length) {
    const c = await cached("opencode");
    limits = u.opencodeLimits(c?.response?.usage ?? c?.usage);
  }
  // Today's and the week's prompts, tokens and cost, read-only. During a v1→v2 migration both stores can hold
  // the same rows: prefer v2's sessions and exclude their v1 copies, so nothing is counted twice. v1's
  // compaction requests and synthetic continuations aren't the person's prompts.
  const todayStart = Date.parse(`${u.todayUtc()}T00:00:00Z`);
  const weekStart = u.weekStartUtc();
  const tokens = (j) => `coalesce(json_extract(${j},'$.tokens.input'),0)+coalesce(json_extract(${j},'$.tokens.output'),0)+coalesce(json_extract(${j},'$.tokens.reasoning'),0)+coalesce(json_extract(${j},'$.tokens.cache.write'),0)`;
  const tables = (await run("sqlite3", ["-readonly", db, "select name from sqlite_master where type='table';"])) ?? "";
  const has = (name) => tables.split("\n").includes(name);
  const hasV2 = has("session_message"), hasV1 = has("message"), hasPart = has("part");
  const v2 = hasV2 && await run("sqlite3", ["-readonly", db, `select
    coalesce(sum(case when time_created >= ${todayStart} and type='user' then 1 else 0 end),0),
    coalesce(sum(case when time_created >= ${todayStart} and type='assistant' then ${tokens("data")} else 0 end),0),
    coalesce(sum(case when time_created >= ${todayStart} and type='assistant' then json_extract(data,'$.cost') else 0 end),0),
    coalesce(sum(case when type='user' then 1 else 0 end),0),
    coalesce(sum(case when type='assistant' then ${tokens("data")} else 0 end),0),
    coalesce(sum(case when type='assistant' then json_extract(data,'$.cost') else 0 end),0)
    from session_message where time_created >= ${weekStart};`]);
  const skip = [
    ...(hasV2 ? [`and not exists (select 1 from session_message sm where sm.session_id = m.session_id and sm.time_created >= ${weekStart})`] : []),
    ...(hasPart ? [
      `and not exists (select 1 from part p where p.session_id = m.session_id and p.message_id = m.id and json_valid(p.data) and json_extract(p.data,'$.type') = 'compaction')`,
      `and (not exists (select 1 from part p where p.session_id = m.session_id and p.message_id = m.id and json_valid(p.data) and coalesce(json_extract(p.data,'$.synthetic'),0) = 1)
        or exists (select 1 from part p where p.session_id = m.session_id and p.message_id = m.id and json_valid(p.data) and json_extract(p.data,'$.type') in ('text','file') and coalesce(json_extract(p.data,'$.synthetic'),0) = 0 and coalesce(json_extract(p.data,'$.ignored'),0) = 0))`,
    ] : []),
  ].join("\n    ");
  const v1 = hasV1 && await run("sqlite3", ["-readonly", db, `select
    coalesce(sum(case when m.time_created >= ${todayStart} and json_extract(m.data,'$.role')='user' then 1 else 0 end),0),
    coalesce(sum(case when m.time_created >= ${todayStart} and json_extract(m.data,'$.role')='assistant' then ${tokens("m.data")} else 0 end),0),
    coalesce(sum(case when m.time_created >= ${todayStart} and json_extract(m.data,'$.role')='assistant' then json_extract(m.data,'$.cost') else 0 end),0),
    coalesce(sum(case when json_extract(m.data,'$.role')='user' then 1 else 0 end),0),
    coalesce(sum(case when json_extract(m.data,'$.role')='assistant' then ${tokens("m.data")} else 0 end),0),
    coalesce(sum(case when json_extract(m.data,'$.role')='assistant' then json_extract(m.data,'$.cost') else 0 end),0)
    from message m where m.time_created >= ${weekStart}
    ${skip};`]);
  const s = u.opencodeStats(v2 || null, v1 || null);
  if (!limits.length && !s.prompts && !s.tokens) return null;
  return u.usage({ plan: limits.length ? "OpenCode Go" : "OpenCode", limits, tokens: s.tokens, prompts: s.prompts,
    cost: s.cost, week: s.week_cost, week_tokens: s.week_tokens, week_prompts: s.week_prompts, spend: !limits.length });
}

async function readCopilot() {
  let { plan, limits } = (await live("copilot", u.NET_TTL, async () => {
    const token = u.copilotToken(
      await read(H(".config/github-copilot/hosts.json")),
      await read(H(".config/gh/hosts.yml")),
      await run("gh", ["auth", "token"]),
      await env("GITHUB_TOKEN"),
    );
    // Its plan and quotas, as the Copilot extension reads them.
    const ask = (scheme) => getJson("https://api.github.com/copilot_internal/user", {
      Authorization: `${scheme} ${token}`,
      Accept: "application/json",
      "Editor-Version": "vscode/1.90.0",
      "User-Agent": "GitHubCopilot/1.190.0",
    }).then(u.copilotUser);
    return token && ((await ask("token")) ?? (await ask("Bearer")));
  })) ?? { plan: null, limits: [] };
  if (!plan) ({ plan, limits } = u.genericCache(await cached("copilot"), "sku") ?? { plan, limits });
  limits = u.noSessionToken(limits);
  return plan || limits.length ? u.usage({ plan: plan ?? "Copilot", limits }) : null;
}

async function readCursor() {
  let { plan, limits } = (await live("cursor", u.NET_TTL, async () => {
    const token = u.cursorToken(await read(H(".cursor/auth.json")), await read(H(".cursor/credentials.json")));
    const auth = { Authorization: `Bearer ${token}` };
    return token && u.cursorParse((await getJson("https://authenticator.cursor.sh/api/usage", auth)) ?? (await getJson("https://api2.cursor.sh/auth/stripe", auth)));
  })) ?? { plan: null, limits: [] };
  if (!limits.length && !plan) ({ plan, limits } = u.genericCache(await cached("cursor"), "membershipType") ?? { plan, limits });
  return plan || limits.length ? u.usage({ plan: plan ?? "Cursor", limits }) : null;
}

/** An API key from its key file, else the app's environment. A JSON file without a key is none. */
async function apiKey(paths, name) {
  for (const path of paths) {
    const text = await read(H(path));
    if (text != null) return u.keyFrom(text);
  }
  return env(name);
}

async function readOpenrouter() {
  let r = await live("openrouter", u.NET_TTL, async () => {
    const key = await apiKey([".config/openrouter/key.txt", ".openrouter/auth.json"], "OPENROUTER_API_KEY");
    const auth = { Authorization: `Bearer ${key}` };
    return key && u.openrouterParse(await getJson("https://openrouter.ai/api/v1/auth/key", auth), await getJson("https://openrouter.ai/api/v1/credits", auth));
  });
  if (!r) r = u.genericCache(await cached("openrouter"));
  return r && (r.plan || r.limits.length) ? u.usage({ plan: r.plan ?? "OpenRouter", limits: r.limits, cost: r.cost, week: r.week, month: r.month }) : null;
}

async function readDeepseek() {
  let r = await live("deepseek", u.NET_TTL, async () => {
    const key = await apiKey([".config/deepseek/key.txt", ".deepseek/auth.json"], "DEEPSEEK_API_KEY");
    return key && u.deepseekParse(await getJson("https://api.deepseek.com/user/balance", { Authorization: `Bearer ${key}` }));
  });
  if (!r) r = u.genericCache(await cached("deepseek"));
  return r && (r.plan || r.limits.length) ? u.usage({ plan: r.plan ?? "DeepSeek", limits: r.limits }) : null;
}

// Amp's credit balances and today's tokens (UTC, as the other agents' days are), from `amp usage`.
async function readAmp() {
  return live("amp", u.AMP_LIVE_TTL, async () => {
    const day = new Date(`${u.todayUtc()}T00:00:00Z`);
    const next = new Date(day.getTime() + 86_400_000);
    const out = await run("amp", ["usage", "--start", day.toISOString().replace(/\.\d{3}Z$/, "Z"), "--end", next.toISOString().replace(/\.\d{3}Z$/, "Z")], 60_000);
    return u.ampParse(out);
  });
}

// Pi has no limits: today's and the week's tokens from its session files, which hold only numbers here.
async function readPi() {
  const s = u.piStats(await lines(PI_LINES, [H(".pi/agent/sessions")]), u.todayUtc(), u.weekStartUtc());
  if (!s.today_tokens && !s.today_prompts && !s.week_tokens) return null;
  return u.usage({ plan: "Pi", limits: [], tokens: s.today_tokens, prompts: s.today_prompts,
    week_tokens: s.week_tokens, week_prompts: s.week_prompts, spend: true });
}

const READERS = {
  claude: readClaude, codex: readCodex, antigravity: readAntigravity, grok: readGrok, opencode: readOpencode,
  copilot: readCopilot, cursor: readCursor, openrouter: readOpenrouter, deepseek: readDeepseek, pi: readPi, amp: readAmp,
};

// The agent's icon from the app's program table: a one-color glyph or a picture.
function icon(p, size, color) {
  if (!p?.icon) return null;
  return p.tint ? svg(p.icon).size(size).flex_none().text_color(color) : image(p.icon).w(size).h(size).flex_none();
}

/** The providers of the agents running now, in the agents' order: quotas are per account, not per agent. */
const providers = () => [...new Set(agents().map(provider).filter(Boolean))];

/** The popup's tabs: the running providers, then the other installed agents' (`installed`, { p, program }),
 *  dimmed, last run first, then in Herdr's order (most picked from its New menu). */
function tabsFor(installed) {
  const running = providers();
  const ran = shared(RAN) ?? {};
  return [
    ...running.map((p) => ({ p, program: agents().find((a) => provider(a) === p)?.program, dim: false })),
    ...installed.filter((x) => !running.includes(x.p)).sort((a, b) => (ran[b.p] ?? 0) - (ran[a.p] ?? 0)).map((x) => ({ ...x, dim: true })),
  ];
}

/** The rows a provider's tab shows: its primary limits, plus Antigravity's Claude & GPT tiers as one. */
const rowsFor = (prov) => {
  const entry = shared(KEY)?.[prov];
  const limits = u.shown(entry, prov)?.limits ?? [];
  const other = u.otherModels(limits.filter((l) => l.primary === false));
  const actual = u.primary(limits).length + (other ? 1 : 0);
  return Math.max(entry ? 1 : (u.ROWS[prov] ?? 1), actual);
};

/** Today's and the week's lines a provider's tab shows: none where the insights' daily bars say it. */
const infoLinesFor = (prov) => {
  if (u.INSIGHTS.includes(prov)) return 0;
  const entry = shared(KEY)?.[prov];
  // A tab that hasn't been read yet may still grow two lines when it is picked.
  if (!entry) return prov === "opencode" || prov === "pi" || prov === "openrouter" ? 2 : 1;
  const us = u.shown(entry, prov);
  if (!us) return 0;
  const today = us.today_tokens != null || us.today_prompts != null || us.today_cost > 0;
  const week = us.week_tokens != null || us.week_prompts != null || us.week_cost > 0 || us.month_cost > 0;
  return Number(today) + Number(week);
};

/** A tab's width: a 14px icon with 8px either side; a name in its place, at 11px, sets its own. */
const tabWidth = (x) => (x.program?.icon ? 31 : Math.max(31, Math.round(u.NAMES[x.p].length * 6.5) + 16));

/** A popup row's height: a line of text and a 3px bar 5px under it, with about 11px above and below, so rows
 *  stand clearly apart and each bar reads as its own label's. */
const ROW = 46;
/** The popup's today/week lines: one 22px line each, after a 9px divider. */
const INFO_ROW = 22;
const INFO_DIVIDER = 9;

/** The insights under a provider's limits, every part fixed so the popup can be sized before it opens: three
 *  sections, each after a 9px divider, with 8px above and below and a 24px heading. The daily bars are 64px, 4px
 *  clear of three 16px label lines; where the money went has a 20px line and three 28px rows; the costliest
 *  sessions three 24px rows. */
const PAD = 8;
const HEAD = 24;
const BARS = 64;
const LABEL = 16;
const INPUT_ROW = 28;
const SESSION_ROW = 24;
const INSIGHT_HEIGHT = 3 * (INFO_DIVIDER + 2 * PAD + HEAD) + (BARS + 4 + 3 * LABEL) + (20 + 3 * INPUT_ROW) + 3 * SESSION_ROW;
/** The popup's width when a tab has insights: room for seven day columns and a row's detail. */
const INSIGHT_WIDTH = 480;

/** The layout block this mod sits in. It sizes it to its text, so it reads as part of the status bar. */
const BLOCK = "herdr-usage";

export default class Usage extends View {
  init(_props, cx) {
    this.sheetFor = props()?.sheet ?? null;
    if (checking()) return;
    if (this.sheetFor) {
      // Redraw as the bar's reads land in shared state; and scan the open tab's last seven days when they're old.
      this.scan(this.sheetFor, cx);
      cx.timer.every(2_000, (cx) => {
        this.scan(this.sheetFor, cx);
        cx.notify();
      });
      return;
    }
    // The installed agents' providers, for the popup's dimmed tabs, known before it opens so it can be sized
    // for them. Herdr checks at most once a minute.
    this.installed = [];
    const known = (cx) => cx.spawn(async () => {
      try {
        const seen = new Set();
        this.installed = (await knownAgents()).flatMap((k) => {
          const p = k.installed ? u.providerOf(k.key) ?? u.providerOf(k.name) : null;
          if (!p || seen.has(p)) return [];
          seen.add(p);
          return [{ p, program: { icon: k.icon, tint: k.tint } }];
        });
      } catch {}
    });
    known(cx);
    cx.timer.every(60_000, known);
    this.refresh(cx);
    cx.timer.every(5_000, (cx) => this.refresh(cx));
  }

  // Each running agent's provider, read again when its numbers are old; and noted as running, at most once a minute.
  refresh(cx) {
    const now = Date.now();
    const ran = shared(RAN) ?? {};
    const stale = providers().filter((p) => now - (ran[p] ?? 0) > 60_000);
    if (stale.length) setShared(RAN, { ...ran, ...Object.fromEntries(stale.map((p) => [p, now])) });
    for (const p of providers()) this.read(p, cx);
  }

  // Reads a provider when its numbers are over CACHE_TTL old and no read is under way. Rendering follows the shared state.
  read(p, cx) {
    const now = Date.now();
    if (now - (shared(KEY)?.[p]?.at ?? 0) < u.CACHE_TTL) return;
    if (now - (shared(READING)?.[p] ?? 0) < READ_TIMEOUT) return;
    setShared(READING, { ...shared(READING), [p]: now });
    cx.spawn(async () => {
      let fresh = null, error = null;
      try {
        fresh = await READERS[p]();
      } catch (e) {
        error = String(e);
        console.log(`herdr-usage: ${p}: ${e}`);
      }
      const all = shared(KEY) ?? {};
      const merged = u.merge(all[p], fresh);
      // A read that returns no limits while the last one had them is a failure too: the old ones stay, dimmed.
      const failed = !fresh || (!fresh.spend && !fresh.limits?.length && Boolean(all[p]?.limitsAt));
      const entry = { ...merged, failed, ...(error && { error }) };
      setShared(KEY, { ...all, [p]: entry });
      // The weekly share as it stands, kept for the popup's daily bars when it says something new.
      const history = shared(HISTORY) ?? {};
      const kept = u.addReading(history[p], u.weeklyReading(fresh?.limits));
      if (kept !== history[p]) setShared(HISTORY, { ...history, [p]: kept });
      setShared(READING, { ...shared(READING), [p]: 0 });
    });
  }

  // A provider's last seven days from its transcripts (helpers/turns.sh), when they're over INSIGHT_TTL old. One
  // scan at a time: a week of Claude transcripts is about a second of awk.
  scan(p, cx) {
    if (!u.INSIGHTS.includes(p) || this.scanning) return;
    if (Date.now() - (shared(INSIGHT)?.[p]?.at ?? 0) < INSIGHT_TTL) return;
    this.scanning = true;
    cx.spawn(async () => {
      let data = null;
      try {
        const text = await runHelper("turns.sh", [p], 60_000);
        data = text == null ? null : u.insights(text, shared(HISTORY)?.[p] ?? []);
      } catch (e) {
        console.log(`herdr-usage: insights ${p}: ${e}`);
      }
      setShared(INSIGHT, { ...shared(INSIGHT), [p]: { at: Date.now(), data } });
      this.scanning = false;
    });
  }

  render() {
    const t = theme();
    if (this.sheetFor) return this.sheet(t);
    // One group per provider, "Claude 5h 75% · 7d 19%": the share left, coloured by the share used; a balance as
    // its amount; a spend-only provider as today's tokens.
    const groups = providers().map((p) => {
      const entry = shared(KEY)?.[p];
      const us = u.shown(entry, p);
      const limits = u.onBar(us?.limits);
      const failed = Boolean(entry?.failed) || Boolean(us?.stale);
      const pic = icon(agents().find((a) => provider(a) === p)?.program, 13, t.muted)?.mr(4);
      const parts = limits.flatMap((l, i) => {
        const used = Math.min(Math.max(l.percent, 0), 1);
        const color = t[u.tone(used)] ?? t.muted;
        const reset = !l.expired && used >= 0.75 && l.resets_at ? u.resetsIn(l.resets_at).replace(/^in /, "") : null;
        return [
          ...(i ? [div().text_color(t.dim).child("·")] : []),
          h_flex().gap(4).items_center()
            .child(div().child(u.shortLabel(l.label)))
            .child(div().font_semibold().text_color(l.expired ? t.dim : l.title ? t.foreground : color).child(l.expired ? "—" : l.title ?? `${Math.round((1 - used) * 100)}%`))
            .when(Boolean(reset), (el) => el.child(div().text_size(10).text_color(t.dim).child(reset))),
        ];
      });
      const spendTokens = !limits.length && us?.spend && us.today_tokens != null ? us.today_tokens : null;
      return h_flex()
        .id(`usage-${p}`)
        .h(22)
        .px(6)
        .gap(6)
        .flex_none()
        .items_center()
        .rounded(5)
        .opacity(failed ? 0.55 : 1)
        .cursor_pointer()
        .hover((s) => s.bg(t.hover))
        .on_click(() => this.open(p))
        // The agent's icon, as herdr-mobile shows it; its name only when it has none.
        .child(pic ?? div().text_color(t.foreground).child(u.NAMES[p]))
        .when(failed, (el) => el.child(div().text_color(t.dim).child("!")))
        .when(!parts.length && spendTokens == null, (el) => el.child(div().text_color(t.dim).child("–")))
        .when(spendTokens != null, (el) => el.child(div().text_color(t.dim).child("today")).child(div().text_color(t.foreground).child(u.formatTokens(spendTokens))))
        .children(parts);
    });
    // Drawn as part of Herdr's status bar: its background, top border and text, after a divider.
    return h_flex().id("usage").size_full().items_center().justify_end().bg(t.chrome).border_t(1).border_color(t.border).text_size(11.8).text_color(t.muted)
      .child(h_flex()
        .id("usage-groups")
        .flex_none()
        .h_full()
        .pl(8)
        .pr(8)
        .items_center()
        .when(groups.length > 0, (el) => el.border_l(1).border_color(t.border))
        // The bar's own 1px border line, between the groups.
        .children(groups.flatMap((g, i) => (i ? [div().w(1).h_full().flex_none().mx(5).bg(t.border), g] : [g])))
        .on_size_change((size, cx) => this.fit(size.width, cx)));
  }

  // The block takes the groups' width, so no gap opens beside them. Only on a real change: resizing saves the layout.
  // The size comes zoomed and the layout zooms its px again, so it's divided by the zoom.
  fit(width, cx) {
    const px = Math.ceil(width / (Number(settings().zoom) || 1));
    if (Math.abs(px - (this.width ?? 0)) < 2) return;
    this.width = px;
    runCommand("layout.resize", { id: BLOCK, px: Math.max(px, 1) });
    cx.notify();
  }

  // The popup on provider p's tab, sized for the tab that shows the most rows, so no tab scrolls or is cut off.
  // Every part has a fixed height: 5px padding twice, the 24px title, ROW-tall rows, the reset line when there is
  // one (a 9px divider and 28px), today/week lines, and the tab row (a 9px divider and 31px). The width fits every
  // tab in one row, 2px apart, and never drops below the room a tab's limits need.
  open(p) {
    const tabs = tabsFor(this.installed);
    const reset = tabs.some((x) => u.shown(shared(KEY)?.[x.p], x.p)?.reset_note) ? 37 : 0;
    // A tab's body: its rows, then its insights or its today/week lines.
    const body = (x) => {
      const info = infoLinesFor(x.p);
      return ROW * rowsFor(x.p) + (u.INSIGHTS.includes(x.p) ? INSIGHT_HEIGHT : info ? INFO_DIVIDER + INFO_ROW * info : 0);
    };
    const tabsHeight = tabs.length > 1 ? INFO_DIVIDER + 31 : 0;
    const height = 10 + 24 + Math.max(...tabs.map(body), ROW) + reset + tabsHeight;
    const least = tabs.some((x) => u.INSIGHTS.includes(x.p)) ? INSIGHT_WIDTH : 280;
    const width = Math.max(least, 10 + tabs.reduce((n, x) => n + tabWidth(x), 0) + 2 * Math.max(tabs.length - 1, 0));
    openOverlay({ mod: "herdr-usage", kind: "popup", width, height, props: { sheet: p, installed: this.installed } });
  }

  sheet(t) {
    const p = this.sheetFor;
    const entry = shared(KEY)?.[p];
    const us = u.shown(entry, p);
    const tabs = tabsFor(props()?.installed ?? []);
    // Primary limits first, then Antigravity's Claude and GPT tiers as one row. The popup was sized for all of
    // them, so a provider that grows a per-model window never hides one.
    const other = u.otherModels((us?.limits ?? []).filter((l) => l.primary === false));
    const limits = [...u.primary(us?.limits), ...(other ? [other] : [])];
    const note = (text) => h_flex().h(ROW).px(8).items_center().text_color(t.dim).child(div().min_w(0).truncate().child(text));
    const divider = () => div().mx(7).my(4).h(1).flex_none().bg(t.border);
    // A limit, ROW tall: its label, its detail ("12 of 300") and when it resets, and the share left, on one line; a
    // 3px bar of the share left under it, draining as it's used. A balance (a `title`, no share) is the line alone.
    const row = (l) => {
      const used = Math.min(Math.max(l.percent, 0), 1);
      const color = l.expired ? t.dim : t[u.tone(used)] ?? t.muted;
      const detail = l.expired ? "reset, waiting for a new reading"
        : [l.status, l.detail, l.resets_at && `resets ${u.resetsIn(l.resets_at)}`].filter(Boolean).join(" · ");
      const line = h_flex().gap(8).items_center()
        .child(div().min_w(0).truncate().text_color(l.expired ? t.dim : t.foreground).child(u.longLabel(l.label)))
        .child(div().flex_1().min_w(0).truncate().text_size(11).text_color(t.dim).child(detail))
        .child(l.expired
          ? div().flex_none().text_color(t.dim).child("—")
          : l.title
            ? div().flex_none().text_color(t.muted).child(l.title)
            // "62% left": the share in its colour, the word small and dim, so it reads plainly in little room.
            : h_flex().flex_none().gap(3).items_baseline()
              .child(div().text_color(color).child(`${Math.round((1 - used) * 100)}%`))
              .child(div().text_size(11).text_color(t.dim).child("left")));
      return v_flex().h(ROW).px(8).gap(5).justify_center().flex_none().child(line)
        .when(!l.title && !l.expired, (el) => el.child(div().w_full().h(3).rounded(2).bg(t.border)
          .child(div().h_full().rounded(2).bg(color).w(`${Math.round((1 - used) * 100)}%`))));
    };
    const today = [
      us?.today_tokens != null && `${u.formatTokens(us.today_tokens)} tokens`,
      us?.today_prompts != null && `${us.today_prompts} prompts`,
      us?.today_cost > 0 && `$${us.today_cost.toFixed(2)}`,
    ].filter(Boolean);
    const week = [
      us?.week_tokens != null && `${u.formatTokens(us.week_tokens)} tokens`,
      us?.week_prompts != null && `${us.week_prompts} prompts`,
      us?.week_cost > 0 && `$${us.week_cost.toFixed(2)}`,
      us?.month_cost > 0 && `month $${us.month_cost.toFixed(2)}`,
    ].filter(Boolean);
    // A provider with insights has its days in the daily bars instead.
    const info = u.INSIGHTS.includes(p) ? []
      : [today.length ? `Today: ${today.join(" · ")}` : null, week.length ? `7 days: ${week.join(" · ")}` : null].filter(Boolean);
    const age = entry?.failed && entry.limitsAt ? u.ago(entry.limitsAt) : entry?.at ? u.ago(entry.at) : null;
    const state = entry?.failed ? `last good reading ${age}` : age ? `updated ${age}` : null;
    const tab = tabs.find((x) => x.p === p);
    const tabRow = (row) => h_flex().gap(2).flex_none().children(row.map((x) => h_flex()
      .id(`tab-${x.p}`)
      .h(31)
      .min_w(31)
      .px(8)
      .justify_center()
      .items_center()
      .rounded(7)
      .when(x.p === p, (el) => el.bg(t.selected))
      .when(x.p !== p, (el) => el.hover((s) => s.bg(t.hover)))
      .tooltip(x.dim ? `${u.NAMES[x.p]} (not running)` : u.NAMES[x.p])
      .on_click((_e, cx) => {
        this.sheetFor = x.p;
        this.read(x.p, cx);
        this.scan(x.p, cx);
        cx.notify();
      })
      .child(div().when(x.dim && x.p !== p, (el) => el.opacity(0.4))
        .child(icon(x.program, 14, x.p === p ? t.foreground : t.muted) ?? div().text_size(11).text_color(t.muted).child(u.NAMES[x.p])))));
    return v_flex()
      .size_full()
      .p(5)
      .bg(t.popover)
      .text_size(12.8)
      // The provider and its plan, as Herdr's popups title themselves.
      .child(h_flex().h(24).px(8).gap(7).items_center().flex_none()
        .when(Boolean(tab?.program?.icon), (el) => el.child(icon(tab.program, 14, t.foreground)))
        .child(div().text_size(13).font_semibold().text_color(t.foreground).child(u.NAMES[p] ?? p))
        .when(Boolean(us?.tier_label), (el) => el.child(div().flex_1().min_w(0).truncate().text_size(11).text_color(t.dim).child(`· ${us.tier_label}`)))
        .when(Boolean(state), (el) => el.child(div().text_size(11).text_color(t.dim).child(state))))
      .child(v_flex().flex_1().min_h(0)
        .when(!entry, (el) => el.child(note("Reading…")))
        .when(Boolean(entry) && !us, (el) => el.child(note(entry.error ? `Read failed: ${entry.error}` : p === "pi" || p === "opencode" ? "No usage recorded yet." : "Not signed in, or the login expired.")))
        .when(Boolean(us) && !limits.length && !us.spend, (el) => el.child(note("No rate limits recorded.")))
        .children(limits.map(row))
        // A usage-limit reset Claude or Codex offers, when one is left.
        .when(Boolean(us?.reset_note), (el) => el.child(divider()).child(h_flex().px(8).h(28).items_center().text_size(11).text_color(t.dim).child(us.reset_note)))
        .when(info.length > 0, (el) => el.child(divider()).child(v_flex().flex_none()
          .children(info.map((line) => h_flex().h(INFO_ROW).px(8).items_center()
            .child(div().min_w(0).truncate().text_size(11).text_color(t.dim).child(line))))))
        .when(u.INSIGHTS.includes(p), (el) => el.children(this.insights(t, p, divider))))
      // One tab per provider, at the bottom: the running ones, then the other installed agents', dimmed.
      .when(tabs.length > 1, (el) => el.child(divider()).child(tabRow(tabs)));
  }
  // The last seven days under the limits, INSIGHT_HEIGHT tall whatever they hold: each day's share of the weekly
  // limit (or its tokens, until two days have readings), what each day cost, where the money went, and the costliest sessions.
  insights(t, p, divider) {
    const d = shared(INSIGHT)?.[p]?.data;
    const small = (text, color = t.dim) => div().min_w(0).truncate().text_size(11).text_color(color).child(text);
    const section = (title, right, children) => v_flex().py(PAD).flex_none()
      .child(h_flex().h(HEAD).px(8).items_center().justify_between()
        .child(div().text_size(11.5).font_semibold().text_color(t.muted).child(title))
        .when(Boolean(right), (el) => el.child(small(right))))
      .children(children);
    const empty = d && !d.sessions.length && d.days.every((x) => !x.tokens && !x.prompts);
    if (!d || empty) {
      const text = shared(INSIGHT)?.[p] && !d ? "Couldn't read the transcripts." : empty ? "No sessions in the last 7 days." : "Reading the last 7 days…";
      return [divider(), h_flex().h(INSIGHT_HEIGHT - INFO_DIVIDER).px(8).items_center().justify_center().flex_none().child(small(text))];
    }
    // The daily bars: the share of the weekly limit each day took, once two days have readings (one day alone is a
    // lone bar); else its cost at API prices; else its tokens. Today is last, brighter.
    const mode = d.days.filter((x) => x.pct != null).length >= 2 ? "pct" : d.usd > 0 ? "usd" : "tokens";
    const value = (x) => (mode === "pct" ? x.pct : mode === "usd" ? x.usd : x.tokens);
    const most = Math.max(...d.days.map((x) => value(x) ?? 0), mode === "pct" ? 1 : mode === "usd" ? 0.01 : 1000);
    const last = d.days.length - 1;
    const today = d.days[last];
    const columns = (f, h) => h_flex().h(h).px(8).gap(10).flex_none()
      .children(d.days.map((x, i) => h_flex().flex_1().min_w(0).justify_center().items_center().child(f(x, i))));
    const bars = h_flex().h(BARS).mb(4).px(8).gap(10).items_end().flex_none().children(d.days.map((x, i) => {
      const v = value(x);
      const h = v > 0 ? Math.max(2, Math.round((v / most) * BARS)) : 0;
      return v_flex().flex_1().min_w(0).h_full().justify_end()
        .child(div().w_full().h(h).rounded(3).bg(i === last ? t.foreground : t.muted).opacity(i === last ? 0.9 : 0.45));
    }));
    const first = (x) => (mode === "pct" ? (x.pct == null ? "–" : `${Math.round(x.pct)}%`) : mode === "usd" ? u.money(x.usd) : u.formatTokens(x.tokens));
    const third = (x) => (mode === "pct" ? (d.usd > 0 ? u.money(x.usd) : u.formatTokens(x.tokens))
      : mode === "usd" ? (x.prompts ? `${u.money(x.usd / x.prompts)}/pr.` : "") : `${x.prompts} pr.`);
    const percent = (x) => (x > 0 && x < 0.1 ? `${(x * 100).toFixed(1)}%` : `${Math.round(x * 100)}%`);
    const share = (part) => (d.usd ? part / d.usd : 0);
    // Where the money went: three costs to act on, each its share of the week's cost as a bar and a number.
    const row = (label, x, detail) => h_flex().h(INPUT_ROW).px(8).gap(10).items_center().flex_none()
      .child(div().w(130).flex_none().truncate().text_color(t.foreground).child(label))
      .child(div().flex_1().min_w(24).h(3).rounded(2).bg(t.border)
        .child(div().h_full().rounded(2).bg(t.muted).w(`${Math.round(Math.min(x, 1) * 100)}%`)))
      .child(h_flex().w(40).flex_none().justify_end().child(small(percent(x), t.muted)))
      .child(div().w(160).flex_none().child(small(detail)));
    const priced = d.usd > 0;
    const paid = [
      d.parts.read > 0 && `cache reads ${u.money(d.parts.read)}`,
      d.parts.write > 0 && `writes ${u.money(d.parts.write)}`,
      d.parts.out > 0 && `output ${u.money(d.parts.out)}`,
      d.parts.input >= 0.01 && `input ${u.money(d.parts.input)}`,
      d.parts.recorded > 0 && `${u.money(d.parts.recorded)} as the agent recorded it`,
      d.unpriced.calls > 0 && `${d.unpriced.calls} calls unpriced (${u.formatTokens(d.unpriced.tokens)} tokens)`,
    ].filter(Boolean).join(" · ");
    const none = d.agg ? "not recorded" : priced ? "none" : "no prices";
    const tools = d.tool.top.slice(0, 2).map((x) => `${x.name} ${u.money(x.usd)}`).join(" · ");
    const session = (s) => h_flex().h(SESSION_ROW).px(8).gap(10).items_center().flex_none()
      .child(div().flex_1().min_w(0).truncate().text_size(12).text_color(t.foreground).child(s.project || "—"))
      .child(div().w(28).flex_none().child(small(u.weekday(s.day))))
      .child(h_flex().w(64).flex_none().justify_end().child(small(`${s.turns} calls`)))
      .child(h_flex().w(44).flex_none().justify_end().child(small(s.usd == null ? u.formatTokens(s.tokens) : u.money(s.usd), t.muted)))
      .child(h_flex().w(72).flex_none().justify_end().child(small(`${u.formatTokens(s.context)} ctx`)))
      .child(h_flex().w(88).flex_none().justify_end().child(small(s.compactions ? `${s.compactions} compaction${s.compactions === 1 ? "" : "s"}` : "")));
    const plural = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;
    return [
      divider(),
      section(mode === "pct" ? "Weekly limit used per day" : mode === "usd" ? "Cost per day at API prices" : "Tokens per day",
        `${plural(today.prompts, "prompt")} today`, [
          bars,
          columns((x, i) => small(first(x), i === last ? t.foreground : t.muted), LABEL),
          columns((x, i) => small(i === last ? "Today" : u.weekday(x.d)), LABEL),
          columns((x) => small(third(x)), LABEL),
        ]),
      divider(),
      section("Where the money went · 7 days", priced ? `${u.money(d.usd)} at API prices` : null, [
        h_flex().h(20).px(8).items_center().flex_none().child(small(paid || "No prices for these models.")),
        row(`Contexts over ${u.LONG_CONTEXT / 1000}k`, share(d.long.usd), d.agg ? "not recorded" : priced ? plural(d.long.calls, "call") : none),
        row("Tool output", share(d.tool.usd), d.agg || !priced ? none : tools || "none"),
        row("Cache misses", share(d.miss.usd), d.agg ? "not recorded" : `${d.miss.idle} after idle · ${d.miss.rewritten} rewritten`),
      ]),
      divider(),
      section(priced ? "Costliest sessions" : "Heaviest sessions", null, [
        ...d.sessions.map(session),
        ...(d.sessions.length < 3 ? [div().h(SESSION_ROW * (3 - d.sessions.length)).flex_none()] : []),
      ]),
    ];
  }
}
