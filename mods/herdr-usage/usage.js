// What an agent's account has used: rate limits from the provider, and today's tokens and prompts
// from its own transcripts. Ported from herdr-bridge's usage.rs. Nothing here imports Herdr, so
// `node --test` covers it; main.js does the reading and passes the text in.

/** Read an agent again after this long. */
export const CACHE_TTL = 30_000;
/** A reading older than this is dimmed: it may no longer be true. It stays until a new one lands. */
export const STALE = 15 * 60_000;
/** Anthropic's usage endpoint answers about once every two minutes; asking more only draws 429s. */
export const CLAUDE_LIVE_TTL = 120_000;
/** Transcripts last written before this many minutes ago hold nothing from today. */
export const RECENT_MINUTES = 26 * 60;

/** `agy` starts every MCP server it's configured with, and `amp usage` is slow: read them this rarely. */
export const AGY_LIVE_TTL = 300_000;
export const AMP_LIVE_TTL = 300_000;
/** The other providers' usage endpoints: asked this rarely, since some are private and some mint a token per call. */
export const NET_TTL = 300_000;

/** The provider an agent's name or app belongs to, or null. In usage.rs's order. */
export function providerOf(name) {
  const n = String(name ?? "").toLowerCase();
  if (n.includes("claude") || n.includes("anthropic")) return "claude";
  if (n.includes("codex") || n.includes("openai") || n.includes("gpt")) return "codex";
  if (n === "agy" || n.includes("antigravity") || n.includes("gemini")) return "antigravity";
  if (n.includes("grok")) return "grok";
  if (n.includes("opencode")) return "opencode";
  if (n.includes("copilot") || n.includes("github")) return "copilot";
  if (n.includes("cursor")) return "cursor";
  if (n.includes("openrouter")) return "openrouter";
  if (n.includes("deepseek")) return "deepseek";
  if (n === "pi" || n.startsWith("pi-")) return "pi";
  if (n === "amp" || n.startsWith("amp-")) return "amp";
  return null;
}

/** The rows to reserve for a provider the popup hasn't read yet, so a tab that gains a per-model window can't
 *  be cut off. A read provider uses its actual rows. */
export const ROWS = { claude: 5, codex: 4, antigravity: 3, grok: 1, opencode: 3, copilot: 3, cursor: 1, openrouter: 2, deepseek: 2, pi: 1, amp: 2 };

/** Each provider's name in the status bar and the popup. */
export const NAMES = {
  claude: "Claude", codex: "Codex", antigravity: "Antigravity", grok: "Grok", opencode: "OpenCode",
  copilot: "Copilot", cursor: "Cursor", openrouter: "OpenRouter", deepseek: "DeepSeek", pi: "Pi", amp: "Amp",
};

/** Other tools' usage files a provider's numbers may be in (ai-usagebar, Omarchy), by name. */
export const CACHE_NAMES = {
  claude: ["anthropic", "claude"],
  codex: ["openai", "codex"],
  antigravity: ["antigravity", "gemini"],
  grok: ["supergrok", "grok"],
  opencode: ["opencode-go", "opencode"],
  copilot: ["copilot", "github-copilot"],
  cursor: ["cursor"],
  openrouter: ["openrouter"],
  deepseek: ["deepseek"],
};
export const CACHE_DIRS = [".cache/ai-usagebar", ".local/state/omarchy/agents/usage", ".local/state/herdr/usage"];

/** A key file's key: `{ "key": … }`, or the file's text itself. */
export function keyFrom(text) {
  if (text == null) return null;
  const json = parse(text);
  if (json && typeof json === "object") return typeof json.key === "string" ? json.key : null;
  return text.trim() || null;
}

/** Today in UTC, as `YYYY-MM-DD`: the transcripts' timestamps are UTC. */
export const todayUtc = (now = Date.now()) => new Date(now).toISOString().slice(0, 10);
/** Midnight UTC six days ago, in ms: the start of a seven-day window ending today. */
export const weekStartUtc = (now = Date.now()) => Date.parse(`${todayUtc(now)}T00:00:00Z`) - 6 * 86_400_000;
const iso = (secs) => new Date(secs * 1000).toISOString().replace(/\.\d{3}Z$/, "Z");

/** "just now", "3 min ago", "2 h ago": an old reading says how old it is. */
export function ago(at, now = Date.now()) {
  const s = Math.max(0, Math.floor((now - at) / 1000));
  if (s < 90) return "just now";
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (s < 86_400) return `${Math.round(s / 3600)} h ago`;
  return `${Math.round(s / 86_400)} d ago`;
}

/** A window's length in seconds, from the limit or its label. A calendar month has no fixed length. */
export function durationOf(limit) {
  if (typeof limit?.duration_s === "number") return limit.duration_s;
  const s = String(limit?.label ?? "");
  if (/5[- ]?h(our)?\b|session/i.test(s)) return 5 * 3600;
  if (/weekly|7-day/i.test(s)) return 7 * 86_400;
  return null;
}

/** How much of a window has passed, against how much of it is used: a bar past its tick is being spent too fast. */
export function pace(limit, now = Date.now()) {
  const duration = durationOf(limit);
  const end = Date.parse(limit?.resets_at ?? "");
  if (!duration || !Number.isFinite(end)) return null;
  const elapsed = Math.min(1, Math.max(0, 1 - (end - now) / (duration * 1000)));
  const used = Math.min(1, Math.max(0, limit.percent));
  const verdict = used > elapsed + 0.1 ? "ahead" : used < elapsed - 0.1 ? "under" : "on pace";
  return { elapsed, left: 1 - elapsed, verdict };
}

/** The pace as a tooltip, or null when the window is unknown. */
export function paceText(limit, now = Date.now()) {
  const p = pace(limit, now);
  if (!p) return null;
  const verdict = { ahead: "using it faster than the window", under: "room to spare", "on pace": "on pace" }[p.verdict];
  return `${Math.round(p.left * 100)}% of the window left · ${verdict}`;
}

/** A limit whose reset time has passed is unknown until the next reading, never a guessed 0%. */
export const isExpired = (limit, now = Date.now()) =>
  typeof limit?.resets_at === "string" && Date.parse(limit.resets_at) < now;
const capital = (s) => (s ? s[0].toUpperCase() + s.slice(1) : s);
const parse = (line) => {
  try {
    return JSON.parse(line);
  } catch {
    return null;
  }
};

// --- Claude Code ---------------------------------------------------------------------------

/** Today's tokens, prompts and latest model from Claude Code transcript lines. */
export function claudeStats(lines, today) {
  let tokens = 0, prompts = 0, model = null, modelAt = "";
  const seen = new Set();
  for (const line of lines) {
    const entry = parse(line);
    const time = entry?.timestamp ?? "";
    if (!time.startsWith(today)) continue;
    const message = entry.message ?? {};
    if (entry.type === "user") {
      // What was typed: a string, or blocks (text, a pasted image), not a tool's result.
      const c = message.content;
      if (entry.isMeta !== true && (typeof c === "string" || (Array.isArray(c) && c.length && c.every((b) => b?.type !== "tool_result")))) prompts++;
    } else if (entry.type === "assistant") {
      const id = message.id ?? "";
      if (id && seen.has(id)) continue;
      if (id) seen.add(id);
      const u = message.usage ?? {};
      tokens += (u.input_tokens ?? 0) + (u.output_tokens ?? 0) + (u.cache_creation_input_tokens ?? 0);
      const m = message.model;
      if (typeof m === "string" && !m.startsWith("<") && (model === null || modelAt < time)) {
        model = m;
        modelAt = time;
      }
    }
  }
  return { tokens, prompts, model };
}

/** The OAuth token and plan in `~/.claude/.credentials.json`, or null. */
export function claudeLogin(text) {
  const creds = parse(text ?? "");
  const oauth = creds?.claudeAiOauth ?? creds;
  if (typeof oauth?.accessToken !== "string") return null;
  // "team" in today's logins, "claude_team" in older ones: show the plan, not the raw word.
  const raw = oauth.subscriptionType ?? oauth.rateLimitTier;
  const plan = typeof raw === "string" ? capital(raw.replace(/^claude_/, "")) || null : null;
  return { token: oauth.accessToken, plan };
}

const CLAUDE_WINDOWS = [
  ["five_hour", "Session (5-hour)", 5 * 3600],
  ["seven_day", "Weekly (7-day)", 7 * 86_400],
  ["seven_day_opus", "Weekly · Opus", 7 * 86_400],
  ["seven_day_sonnet", "Weekly · Sonnet", 7 * 86_400],
];

/** Limits from Anthropic's usage endpoint (or the claude CLI's reply), or null when it didn't answer with
 *  any (e.g. rate_limit_error). Scoped weekly limits keep their model name. */
export function claudeLimits(resp) {
  const limits = [];
  if (Array.isArray(resp?.limits) && resp.limits.length) {
    for (const item of resp.limits) {
      if (typeof item?.percent !== "number") continue;
      const kind = String(item.kind ?? "");
      const scope = item.scope?.model?.display_name ?? item.scope?.surface ?? null;
      const label = kind.includes("session") ? "Session (5-hour)" : scope ? `Weekly · ${scope}` : "Weekly (7-day)";
      limits.push({ label, percent: item.percent / 100, resets_at: item.resets_at ?? null, duration_s: kind.includes("session") ? 5 * 3600 : 7 * 86_400 });
    }
  } else {
    for (const [key, label, duration_s] of CLAUDE_WINDOWS) {
      const used = resp?.[key]?.utilization;
      if (typeof used === "number") limits.push({ label, percent: used / 100, resets_at: resp[key].resets_at ?? null, duration_s });
    }
  }
  return limits.length ? limits : null;
}

/** The claude CLI's `get_usage` reply as a plan and limits, or null. Runs no prompt and starts no turn. */
export function claudeCli(text) {
  const reply = String(text ?? "").split("\n").map(parse).find((m) => m?.type === "control_response");
  const res = reply?.response;
  if (res?.subtype !== "success") return null;
  const body = res.response ?? {};
  const limits = claudeLimits(body.rate_limits ?? {});
  if (!limits) return null;
  return { plan: typeof body.subscription_type === "string" ? capital(body.subscription_type.replace(/^claude_/, "")) : null, limits };
}

/** Claude's extra usage (paying past the limits), when it's on: popup only, not the bar. Amounts come in minor
 *  units, `decimal_places` of them. */
export function claudeExtra(resp) {
  const x = resp?.extra_usage;
  if (x?.is_enabled !== true) return null;
  const places = Number.isInteger(x.decimal_places) ? x.decimal_places : 2;
  const money = (n) => `${(n / 10 ** places).toFixed(places)} ${x.currency ?? "USD"}`;
  const used = typeof x.used_credits === "number" ? x.used_credits : 0;
  const percent = typeof x.utilization === "number" ? x.utilization / 100 : x.monthly_limit > 0 ? used / x.monthly_limit : null;
  if (percent === null) return { label: "Extra usage", percent: 0, title: `${money(used)} used`, bar: false };
  return { label: "Extra usage", percent, detail: x.monthly_limit > 0 ? `${money(used)} of ${money(x.monthly_limit)}` : null, bar: false };
}

// --- Codex ---------------------------------------------------------------------------------

/** Today's tokens and prompts, the latest model and the rate limits its logs last recorded, from
 *  `{ file, line }` pairs of Codex session logs. A session's tokens are its last total of today. */
export function codexStats(entries, today) {
  let prompts = 0, model = null, modelAt = "", logCredits = null;
  const sessions = new Map();
  const logGroups = new Map();
  for (const { file, line } of entries) {
    const entry = parse(line);
    if (!entry) continue;
    const time = String(entry.timestamp ?? "");
    const p = entry.payload ?? {};
    if (entry.type === "event_msg" && p.type === "token_count") {
      const total = p.info?.total_token_usage?.total_tokens;
      if (typeof total === "number" && time.startsWith(today)) sessions.set(file, total);
      const rl = p.rate_limits;
      if (rl && typeof rl === "object") {
        const id = rl.limit_id ?? rl.limitId ?? "codex";
        const seen = logGroups.get(id);
        if (!seen || seen.at < time) logGroups.set(id, { at: time, group: { limit_name: rl.limit_name ?? rl.limitName, primary: rl.primary, secondary: rl.secondary } });
        if (rl.credits) logCredits = rl.credits;
      }
    } else if (entry.type === "event_msg" && (p.type === "user_message" || p.type === "task_started") && time.startsWith(today)) {
      prompts++;
    } else if (entry.type === "turn_context" && typeof p.model === "string" && (model === null || modelAt < time)) {
      model = p.model;
      modelAt = time;
    }
  }
  let tokens = 0;
  for (const t of sessions.values()) tokens += t;
  const logLimits = logGroups.size ? Object.fromEntries([...logGroups].map(([id, x]) => [id, x.group])) : null;
  return { tokens, prompts, model, logLimits, logCredits };
}

/** The token and account in `~/.codex/auth.json`, or null. */
export function codexLogin(text) {
  const t = parse(text ?? "")?.tokens;
  return typeof t?.access_token === "string" ? { token: t.access_token, account: t.account_id ?? "" } : null;
}

/** A usage window from either Codex source: the endpoint's snake_case or app-server's camelCase. */
const codexWindow = (w) => ({
  used_percent: w?.used_percent ?? w?.usedPercent,
  window_minutes: w?.window_minutes ?? w?.windowDurationMins
    ?? (typeof w?.limit_window_seconds === "number" ? Math.floor(w.limit_window_seconds / 60) : undefined),
  resets_at: w?.resets_at ?? w?.resetsAt ?? w?.reset_at,
  resets_in_seconds: w?.resets_in_seconds,
});

const codexGroup = (g, name) => ({
  limit_name: name ?? g?.limit_name ?? g?.limitName,
  primary: codexWindow(g?.primary ?? g?.primary_window),
  secondary: codexWindow(g?.secondary ?? g?.secondary_window),
});

/** Codex's usage endpoint's answer as its plan and per-model window groups, or null. */
export function codexLive(resp) {
  const byId = resp?.rate_limits_by_limit_id ?? resp?.rateLimitsByLimitId;
  const extras = Array.isArray(resp?.additional_rate_limits) ? resp.additional_rate_limits : [];
  let windows = null;
  if (byId && typeof byId === "object") {
    windows = Object.fromEntries(Object.entries(byId).map(([id, g]) => [id, codexGroup(g)]));
  } else if (resp?.rate_limit && typeof resp.rate_limit === "object") {
    const rl = resp.rate_limit;
    windows = { [rl.limit_id ?? rl.limitId ?? "codex"]: codexGroup(rl) };
  }
  for (const e of extras) {
    if (!e || typeof e !== "object") continue;
    const id = e.limit_id ?? e.limitId ?? e.limit_name ?? e.limitName ?? "extra";
    windows = { ...(windows ?? {}), [id]: codexGroup(e) };
  }
  if (!windows) return null;
  const plan = resp.plan_type ?? null;
  return { plan: typeof plan === "string" ? capital(plan) : null, windows, credits: resp.credits ?? null, reset: codexReset(resp) };
}

/** The codex app-server's `account/rateLimits/read` reply as a plan and per-model window groups, or null. */
export function codexRpc(text) {
  const lines = String(text ?? "").split("\n").map(parse);
  const reply = lines.find((m) => m?.id === 2);
  if (reply) {
    if (reply.error) return null;
    const result = reply.result ?? {};
    const byId = result.rateLimitsByLimitId ?? (result.rateLimits ? { [result.rateLimits.limitId ?? "codex"]: result.rateLimits } : null);
    if (!byId || typeof byId !== "object") return null;
    const plan = result.rateLimits?.planType ?? Object.values(byId)[0]?.planType ?? null;
    const credits = result.rateLimits?.credits ?? Object.values(byId)[0]?.credits ?? null;
    const reset = result.rateLimitResetCredits?.availableCount ?? result.rateLimitResetCredits?.available_count;
    return {
      plan: typeof plan === "string" ? capital(plan) : null,
      windows: byId,
      credits: credits ? { has_credits: credits.hasCredits === true, unlimited: credits.unlimited === true, balance: credits.balance } : null,
      reset: typeof reset === "number" && reset > 0 ? { count: reset } : null,
    };
  }
  const snap = lines.find((m) => m?.snapshot)?.snapshot ?? null;
  const rl = snap?.payload?.rate_limits ?? snap?.rate_limits ?? null;
  if (!rl || typeof rl !== "object") return null;
  const id = rl.limit_id ?? rl.limitId ?? "codex";
  const plan = rl.plan_type ?? rl.planType ?? null;
  return {
    plan: typeof plan === "string" ? capital(plan) : null,
    windows: { [id]: { limit_name: rl.limit_name ?? rl.limitName, primary: rl.primary, secondary: rl.secondary } },
    credits: null, reset: null,
  };
}

/** Codex's credits (from its usage endpoint or its logs), when it has any: popup only, not the bar. */
export function codexCredits(c) {
  if (c?.has_credits !== true) return null;
  return { label: "Credits", percent: 0, title: c.unlimited === true ? "Unlimited" : `${c.balance ?? 0} left`, bar: false };
}

/** Codex's windows as limits: one row per window, per model group when it reports more than one. */
export function codexLimits(windows, now = Date.now()) {
  const groups = windows?.primary || windows?.secondary || windows?.primary_window ? { codex: windows } : windows ?? {};
  const limits = [];
  for (const [id, g] of Object.entries(groups)) {
    if (!g || typeof g !== "object") continue;
    const name = id === "codex" ? null : (g.limit_name ?? g.limitName ?? id);
    for (const key of ["primary", "secondary"]) {
      const w = g[key] ?? g[`${key}_window`];
      const used = w?.used_percent ?? w?.usedPercent;
      if (typeof used !== "number") continue;
      const m = w.window_minutes ?? w.windowDurationMins
        ?? (typeof w?.limit_window_seconds === "number" ? Math.floor(w.limit_window_seconds / 60) : undefined);
      const base = m === 10080 ? "Weekly (7-day)" : m === 43200 ? "Monthly" : typeof m !== "number" ? "Rate limit"
        : m % 60 === 0 ? `${m / 60}-hour window` : `${m}-minute window`;
      const label = !name ? base : base === "Weekly (7-day)" ? `Weekly · ${name}` : `${base} · ${name}`;
      const resetAt = w.resets_at ?? w.resetsAt;
      const resets_at = typeof resetAt === "string" ? resetAt
        : typeof resetAt === "number" ? iso(resetAt)
        : typeof w.resets_in_seconds === "number" ? iso(Math.floor(now / 1000) + w.resets_in_seconds) : null;
      limits.push({ label, percent: used / 100, resets_at, duration_s: typeof m === "number" ? m * 60 : undefined });
    }
  }
  return limits;
}

/** Claude's or Codex's limits from another tool's usage file. */
export function claudeCache(json) {
  if (!json) return null;
  const limits = (Array.isArray(json.limits) ? json.limits : []).map((l) => {
    if (l.label) return { ...l, duration_s: l.duration_s ?? durationOf(l) };
    const kind = String(l.kind ?? "");
    const scope = l.scope?.model?.display_name ?? l.scope?.surface ?? null;
    const label = kind.includes("session") ? "Session (5-hour)" : scope ? `Weekly · ${scope}` : "Weekly (7-day)";
    return { ...l, label, duration_s: kind.includes("session") ? 5 * 3600 : 7 * 86_400 };
  });
  return { plan: json.tierLabel ?? json.tier_label ?? null, limits };
}
export const codexCache = (json) => json && { plan: json.tierLabel ?? json.plan_type ?? null, limits: Array.isArray(json.limits) ? json.limits : [] };

// --- Antigravity / Gemini CLI --------------------------------------------------------------

/** The model a `Model Selection` change in an Antigravity prompt switched to, or null. */
export function antigravityModel(content) {
  const pos = String(content ?? "").indexOf("Model Selection` from ");
  if (pos < 0) return null;
  const rest = content.slice(pos + 22);
  const to = rest.indexOf(" to ");
  if (to < 0) return null;
  const after = rest.slice(to + 4);
  const end = [". No need", "</", "\n"].map((s) => after.indexOf(s)).find((i) => i >= 0);
  const m = (end === undefined ? after : after.slice(0, end)).trim().replace(/\.+$/, "");
  return m || null;
}

/** Today's tokens, prompts and model from Antigravity CLI brain transcripts and Gemini CLI chats. */
export function antigravityStats(brainLines, geminiLines, today) {
  let tokens = 0, prompts = 0, model = null, modelAt = "";
  const pick = (m, time) => {
    if (m && (model === null || modelAt < time)) {
      model = m;
      modelAt = time;
    }
  };
  for (const line of brainLines) {
    const step = parse(line);
    const time = step?.created_at ?? "";
    if (!time.startsWith(today)) continue;
    if (step.type === "USER_INPUT") {
      prompts++;
      pick(antigravityModel(step.content), time);
    }
    tokens += (step.input_tokens ?? 0) + (step.output_tokens ?? 0) + (step.cache_read_tokens ?? 0);
  }
  for (const line of geminiLines) {
    const entry = parse(line);
    const time = entry?.timestamp ?? "";
    if (!time.startsWith(today)) continue;
    if (entry.type === "user") prompts++;
    else if (entry.type === "gemini") {
      const t = entry.tokens ?? {};
      tokens += (t.input ?? 0) + (t.output ?? 0) + (t.thoughts ?? 0);
      pick(typeof entry.model === "string" ? entry.model : null, time);
    }
  }
  return { tokens, prompts, model };
}

/** A non-Gemini Antigravity bucket (the Claude / GPT tiers sharing the plan): listed, never the headline. */
export const antigravityIsSecondary = (text) => ["claude", "anthropic", "gpt", "openai", "codex"].some((m) => String(text).toLowerCase().includes(m));

/** Limits from `agy -p /usage --output-format json`: the 5-hour bucket before the weekly one. */
export function antigravityProbe(data) {
  const limits = [];
  for (const g of data?.command?.data?.groups ?? []) {
    const group = g?.name ?? "";
    const order = (b) => (b?.window === "5h" ? 0 : b?.window === "weekly" ? 1 : 2);
    for (const b of [...(g?.buckets ?? [])].sort((a, b) => order(a) - order(b))) {
      const used = Math.min(Math.max(1 - (b.remaining_fraction ?? 1), 0), 1);
      const name = b.name ?? "Limit";
      const label = group === "Gemini Models"
        ? b.window === "5h" ? "Session (5-hour)" : b.window === "weekly" ? "Weekly (7-day)" : name
        : group ? `${group} ${name}` : name;
      const duration_s = b.window === "5h" ? 5 * 3600 : b.window === "weekly" ? 7 * 86_400 : undefined;
      limits.push({ label, percent: Math.round(used * 100) / 100, resets_at: b.reset_time ?? null, ...(duration_s && { duration_s }), primary: !antigravityIsSecondary(`${group} ${name}`) });
    }
  }
  return limits;
}

/** Backfills `primary` on limits that lack it (another tool's usage file), from their label. */
export const tagPrimary = (limits) => limits.map((l) => ("primary" in l ? l : { ...l, primary: !antigravityIsSecondary(l.label ?? "") }));

// --- Grok ----------------------------------------------------------------------------------

/** Today's tokens, prompts and model from Grok's `updates.jsonl` turn_completed lines. */
export function grokStats(lines, today) {
  let tokens = 0, prompts = 0, model = null, modelAt = "";
  for (const line of lines) {
    const entry = parse(line);
    const time = entry?.timestamp ?? "";
    if (!time.startsWith(today)) continue;
    const usage = (entry.params?.update ?? entry).usage;
    if (!usage || typeof usage !== "object") continue;
    prompts++;
    tokens += (usage.inputTokens ?? 0) + (usage.outputTokens ?? 0);
    for (const name of Object.keys(usage.modelUsage ?? {})) {
      if (model === null || modelAt < time) {
        model = name;
        modelAt = time;
      }
    }
  }
  return { tokens, prompts, model };
}

/** Grok's OAuth login in `~/.grok/auth.json`: never an API key, which the billing endpoint doesn't take. */
export function grokLogin(text) {
  const map = parse(text ?? "");
  if (!map || typeof map !== "object") return null;
  const entry = Object.values(map).find((e) => ["oidc", "oauth", ""].includes(e?.auth_mode ?? ""));
  const key = entry?.key;
  if (typeof key !== "string" || !key || key.startsWith("sk-") || key.startsWith("xai-")) return null;
  return { key, userId: entry.user_id ?? "" };
}

/** Grok's billing endpoint's answer as its plan and weekly limit. */
export function grokBilling(resp) {
  if (!resp || typeof resp !== "object") return null;
  const limits = typeof resp.creditUsagePercent === "number"
    ? [{ label: "Weekly SuperGrok Limit", percent: resp.creditUsagePercent / 100, resets_at: resp.currentPeriod?.end ?? resp.billingPeriodEnd ?? null, duration_s: 7 * 86_400 }]
    : [];
  return { plan: resp.plan ?? resp.tier ?? null, limits };
}

/** The plan Grok's settings cache names. */
export const grokTier = (text) => parse(parse(text ?? "")?.payload ?? "")?.settings?.subscription_tier_display ?? null;

/** Grok's plan and limits from another tool's usage file. */
export function grokCache(json) {
  if (!json) return null;
  const snap = json.snapshot;
  const limits = Array.isArray(json.limits) ? json.limits
    : typeof snap?.percent === "number" ? [{ label: "Weekly SuperGrok Limit", percent: snap.percent / 100, resets_at: snap.reset_at ?? null }] : [];
  return { plan: json.tierLabel ?? snap?.plan ?? null, limits };
}

// --- OpenCode Go ---------------------------------------------------------------------------

/** Today's and the week's prompts, tokens and cost from OpenCode's database: sqlite3's
 *  `today prompts|tokens|cost|week prompts|tokens|cost` line per message store. A 3-field line is today
 *  only (another tool's cache). Tokens as Claude's are counted: input, output, reasoning and cache writes. */
export function opencodeStats(...outputs) {
  let prompts = 0, tokens = 0, cost = 0, week_prompts = 0, week_tokens = 0, week_cost = 0;
  for (const out of outputs) {
    const n = String(out ?? "").trim().split("|").map(Number);
    if (n.length >= 6) {
      const [p, t, c, wp, wt, wc] = n;
      if (Number.isFinite(p)) prompts += p;
      if (Number.isFinite(t)) tokens += t;
      if (Number.isFinite(c)) cost += c;
      if (Number.isFinite(wp)) week_prompts += wp;
      if (Number.isFinite(wt)) week_tokens += wt;
      if (Number.isFinite(wc)) week_cost += wc;
    } else {
      const [p, t, c] = n;
      if (Number.isFinite(p)) prompts += p;
      if (Number.isFinite(t)) tokens += t;
      if (Number.isFinite(c)) cost += c;
    }
  }
  return { prompts, tokens, cost, week_prompts, week_tokens, week_cost };
}

/** OpenCode Go's key: OpenCode v2's active credential (sqlite3's output), else the first auth file that has
 *  one (`opencode-go` or `opencode`). */
export function opencodeKey(dbOut, ...authTexts) {
  const key = parse(dbOut ?? "")?.key;
  if (typeof key === "string") return key;
  for (const text of authTexts) {
    const auth = parse(text ?? "");
    const found = auth?.["opencode-go"]?.key ?? auth?.opencode?.key;
    if (typeof found === "string") return found;
  }
  return null;
}

/** The three windows of `GET /zen/go/v1/usage`: a rolling 5-hour, a weekly and a monthly budget. A window the
 *  provider calls `rate-limited` says so on its row; a calendar month has no fixed length to pace against. */
export function opencodeLimits(usage) {
  return [["rolling", "5-hour", 5 * 3600], ["weekly", "Weekly", 7 * 86_400], ["monthly", "Monthly", null]].flatMap(([key, label, duration_s]) => {
    const w = usage?.[key];
    if (typeof w?.percent !== "number") return [];
    return [{ label, percent: w.percent / 100, resets_at: w.resetsAt ?? null, ...(duration_s && { duration_s }), ...(w.status && w.status !== "ok" && { status: w.status }) }];
  });
}

// --- Copilot, Cursor, OpenRouter, DeepSeek -------------------------------------------------

/** A GitHub token: Copilot's hosts.json, gh's hosts.yml, `gh auth token`, or $GITHUB_TOKEN. */
export function copilotToken(hostsJson, ghHostsYml, ghToken, env) {
  const t = parse(hostsJson ?? "")?.["github.com"]?.oauth_token;
  if (typeof t === "string") return t;
  for (const line of String(ghHostsYml ?? "").split("\n")) {
    const m = /^\s*oauth_token:\s*(\S+)/.exec(line);
    if (m) return m[1];
  }
  return String(ghToken ?? "").trim() || String(env ?? "").trim() || null;
}

/** Copilot's plan and quotas from `copilot_internal/user`: premium requests, and chat and completions where
 *  the plan limits them (Free). An unlimited quota isn't a limit, nor one the plan doesn't include (Free's
 *  premium requests: `entitlement` 0, `has_quota` false). */
export function copilotUser(resp) {
  if (!resp || typeof resp !== "object" || (!resp.copilot_plan && !resp.quota_snapshots)) return null;
  const resets_at = resp.quota_reset_date_utc ?? resp.quota_reset_date ?? null;
  const limits = [["premium_interactions", "Premium requests"], ["chat", "Chat"], ["completions", "Completions"]].flatMap(([key, label]) => {
    const q = resp.quota_snapshots?.[key];
    if (!q || q.unlimited === true || q.has_quota === false || q.entitlement === 0 || typeof q.percent_remaining !== "number") return [];
    const detail = q.entitlement > 0 && typeof q.remaining === "number" ? `${Math.round(q.remaining)} of ${q.entitlement}` : null;
    return [{ label, percent: Math.min(Math.max(1 - q.percent_remaining / 100, 0), 1), resets_at, detail }];
  });
  // The sku says Free ("free_limited_copilot") where the plan says "individual".
  const plan = /free/.test(resp.access_type_sku ?? "") ? "free" : resp.copilot_plan;
  return { plan: typeof plan === "string" ? `Copilot ${capital(plan)}` : "Copilot", limits };
}
// --- Limit resets (Claude, Codex) ----------------------------------------------------------

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
/** "22 Oct", in UTC as the agents' days are: by hand, since Herdr's runtime has no Intl. */
const day = (iso) => {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? null : `${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]}`;
};

/** The usage-limit resets Claude offers (its "one usage-limit reset" campaigns), with how many are left and
 *  the earliest expiry, or null. Anthropic keeps them under a codename, `cedar_ember`, one grant per campaign. */
export function claudeReset(resp, now = Date.now()) {
  const grants = resp?.cedar_ember?.grants;
  if (!Array.isArray(grants)) return null;
  const live = grants.filter((g) => typeof g?.resets_left === "number" && g.resets_left > 0
    && (!g.ends_at || Date.parse(g.ends_at) > now));
  if (!live.length) return null;
  const ends = live.map((g) => Date.parse(g.ends_at)).filter(Number.isFinite);
  return { count: live.reduce((n, g) => n + g.resets_left, 0), until: ends.length ? new Date(Math.min(...ends)).toISOString() : null };
}

/** The manual rate-limit resets Codex has left (`rate_limit_reset_credits`), or null. */
export function codexReset(resp) {
  const n = resp?.rate_limit_reset_credits?.available_count;
  return typeof n === "number" && n > 0 ? { count: n } : null;
}

/** A reset line for the popup: "1 limit reset available · expires 22 Oct", or null. */
export function resetNote(reset) {
  if (!reset?.count) return null;
  const until = reset.until && day(reset.until);
  return `${reset.count} limit reset${reset.count === 1 ? "" : "s"} available${until ? ` · expires ${until}` : ""}`;
}

/** Another tool's usage file may list the token's expiry, which usage.rs called a "Session Token" limit: not a quota. */
export const noSessionToken = (limits) => (limits ?? []).filter((l) => l.label !== "Session Token");

/** Cursor's token from its auth files' texts. */
export function cursorToken(...texts) {
  for (const text of texts) {
    const v = parse(text ?? "");
    const t = v?.accessToken ?? v?.token;
    if (typeof t === "string") return t;
  }
  return null;
}

const MEMBERSHIPS = { pro: "Cursor Pro", business: "Cursor Business", hobby: "Cursor Hobby" };
/** Cursor's usage endpoint's answer: its plan, and its fast requests this month. */
export function cursorParse(resp) {
  const m = resp?.membershipType ?? resp?.plan;
  const plan = typeof m === "string" ? MEMBERSHIPS[m.toLowerCase()] ?? m : null;
  const fast = resp?.fastRequests ?? resp?.gpt4Usage;
  const limits = typeof fast?.numRequests === "number" && fast.maxRequestUsage > 0
    ? [{ label: "Fast Requests", percent: Math.min(Math.max(fast.numRequests / fast.maxRequestUsage, 0), 1), resets_at: resp.startOfMonth ?? null }]
    : [];
  return { plan, limits };
}

/** OpenRouter's key endpoint's answer (its credit limit, today's spend) and `/credits` (the balance). */
export function openrouterParse(resp, credits) {
  const data = resp?.data;
  if (!data) return null;
  const used = data.usage ?? 0;
  const limits = data.limit > 0 ? [{ label: "Credit Limit", percent: Math.min(Math.max(used / data.limit, 0), 1), detail: `$${used.toFixed(2)} of $${data.limit.toFixed(2)}` }]
    : data.is_free_tier === true ? [{ label: "Free Tier", percent: 0 }] : [];
  // The account's balance (`/credits`): for pay-as-you-go, the money left is the limit.
  const c = credits?.data;
  if (typeof c?.total_credits === "number" && typeof c.total_usage === "number") {
    limits.push({ label: "Balance", percent: 0, title: `$${(c.total_credits - c.total_usage).toFixed(2)}` });
  }
  // Not the key's `label`: it's often the key itself, shortened ("sk-or-v1-0e6…").
  return { plan: "OpenRouter", limits, cost: typeof data.usage_daily === "number" ? data.usage_daily : null,
    ...(typeof data.usage_weekly === "number" && { week: data.usage_weekly }),
    ...(typeof data.usage_monthly === "number" && { month: data.usage_monthly }) };
}

/** DeepSeek's balance: shown as a `title`, since a balance has no share used. */
export function deepseekParse(resp) {
  if (!resp || typeof resp !== "object") return null;
  const limits = (resp.balance_infos ?? []).map((b) => {
    const curr = b.currency ?? "USD";
    // Granted credit is spent first and may expire; topped-up is what was paid.
    const detail = b.granted_balance != null && b.topped_up_balance != null ? `${b.granted_balance} granted · ${b.topped_up_balance} paid` : null;
    return { label: `Balance (${curr})`, percent: 0, title: `${b.total_balance ?? "0"} ${curr}`, detail };
  });
  return { plan: "DeepSeek API", limits };
}

/** Another tool's usage file for Copilot, Cursor, OpenRouter or DeepSeek: its plan under `alt`. */
export const genericCache = (json, alt) => json && { plan: json.tierLabel ?? (alt ? json[alt] : null) ?? null, limits: Array.isArray(json.limits) ? json.limits : [] };

// --- Amp -----------------------------------------------------------------------------------

/** `amp usage`'s Markdown: a `**<pool>:** $<left> remaining` line per balance (`$<left>/$<total>` for one
 *  that refills, which makes it a limit), then `Total tokens:` and `Total recorded cost:`. A balance with
 *  no total has no share, so it goes in the plan. Amp records no prompts: unknown, not zero. */
export function ampParse(text) {
  const dollars = (s) => {
    const m = /^\$([\d,.]+)$/.exec(s.trim());
    return m ? Number(m[1].replaceAll(",", "")) : null;
  };
  const limits = [], balances = [];
  let tokens = null, cost = null;
  for (const line of String(text ?? "").split("\n")) {
    const pool = /^\*\*(.+?):\*\*(.*?) remaining/.exec(line);
    if (pool) {
      const amount = pool[2].trim();
      const [left, total] = amount.split("/").map(dollars);
      if (amount.includes("/") && left != null && total > 0) limits.push({ label: pool[1], percent: Math.min(Math.max(1 - left / total, 0), 1) });
      else balances.push(`${pool[1]}: ${amount} left`);
    } else if (line.startsWith("Total tokens:")) {
      const n = Number(line.slice(13).trim().replaceAll(",", ""));
      if (Number.isFinite(n)) tokens = n;
    } else if (line.startsWith("Total recorded cost:")) {
      cost = line.slice(20).trim();
    }
  }
  if (!limits.length && !balances.length && tokens === null) return null;
  const spent = cost ? Number(cost.replace(/[$,]/g, "")) : NaN;
  return { tier_label: balances.join(" · ") || "Amp", limits, today_tokens: tokens ?? 0, ...(spent > 0 && { today_cost: spent }) };
}

// --- Pi ------------------------------------------------------------------------------------

/** Today's and the week's tokens, prompts and latest model from Pi's session files. A reply's `usage` is
 *  counted only as one of the message's own fields, never inside a tool call's arguments. */
export function piStats(lines, today, weekStart) {
  let today_tokens = 0, today_prompts = 0, week_tokens = 0, week_prompts = 0;
  let model = null, modelAt = "";
  for (const line of lines) {
    const entry = parse(line);
    if (entry?.type !== "message") continue;
    const at = Date.parse(entry.timestamp ?? "");
    if (!Number.isFinite(at)) continue;
    const message = entry.message ?? {};
    if (message.role === "user" && at >= weekStart) {
      week_prompts++;
      if (String(entry.timestamp).startsWith(today)) today_prompts++;
    }
    if (message.role !== "assistant") continue;
    const usage = message.usage;
    if (!usage || typeof usage !== "object") continue;
    const total = typeof usage.totalTokens === "number" && usage.totalTokens > 0 ? usage.totalTokens
      : (usage.input ?? 0) + (usage.output ?? 0) + (usage.cacheRead ?? 0) + (usage.cacheWrite ?? 0);
    if (!(total > 0)) continue;
    if (at >= weekStart) week_tokens += total;
    if (String(entry.timestamp).startsWith(today)) today_tokens += total;
    const name = message.model ?? message.modelId ?? null;
    if (typeof name === "string" && (model === null || modelAt < entry.timestamp)) {
      model = name;
      modelAt = entry.timestamp;
    }
  }
  return { today_tokens, today_prompts, week_tokens, week_prompts, model };
}

// --- Insights: where the money went --------------------------------------------------------

/** The providers whose transcripts record every model call's tokens, so the popup can show insights. */
export const INSIGHTS = ["claude", "codex", "grok", "opencode", "antigravity"];
/** A call whose context is over this many tokens is a long one. */
export const LONG_CONTEXT = 200_000;
const DAY = 86_400_000;
const WEEK = 7 * DAY;
const SAME_WINDOW = 3_600_000;
/** How long a prompt cache lives: Anthropic's 1-hour cache when the call before wrote to it, else 5 minutes. */
const cacheLife = (call) => (call.write1h > 0 ? 3_600_000 : 300_000);

/** API prices, USD per 1M tokens, from Anthropic's model table, OpenAI's and Google's pricing pages (read
 *  2026-12-04): [input, cache read, output], and the rates for a whole call over `over` input tokens. Anthropic
 *  charges a cache write 1.25× input (5-minute cache) or 2× (1-hour); OpenAI and Google don't charge writes.
 *  Claude Code, Codex and Antigravity record no cost, so they're priced here; Grok and OpenCode record their own.
 *  Haiku 5.5's and Sonnet 4.6's cache reads aren't printed: 0.1× input, Anthropic's usual. A model not listed
 *  (codex-auto-review, retired Gemini Flash models) is unpriced, never $0. */
export const PRICES = {
  "claude-fable-5-2": [8, 0.2, 40],
  "claude-opus-5-5": [4, 0.2, 20],
  "claude-sonnet-5-5": [2, 0.1, 10],
  "claude-haiku-5-5": [0.1, 0.01, 0.5, { over: 100_000, rates: [0.5, 0.05, 2.5] }],
  "claude-sonnet-4-6": [3, 0.3, 15],
  "gpt-6.1-sol": [2, 0.1, 10, { over: 272_000, rates: [4, 0.2, 15] }],
  "gpt-6-luna": [0.1, 0.01, 0.5, { over: 272_000, rates: [0.2, 0.02, 0.75] }],
  "gpt-6.1-terra": [1, 0.05, 5, { over: 272_000, rates: [2, 0.1, 7.5] }],
  "gpt-6-astra": [10, 1, 50, { over: 272_000, rates: [20, 2, 75] }],
  "gemini-4-hydrogen": [1.5, 0.075, 7.5],
  "gemini-4-neon": [3, 0.15, 15],
  "gemini-4-carbon": [4, 0.2, 20],
};

/** A model's price row: its id ("claude-opus-5-5"), or Antigravity's display name ("Gemini 4 Hydrogen (Medium)",
 *  "Claude Sonnet 4.6 (Thinking)"), whose effort or thinking in brackets doesn't change the price. */
export function priceOf(model) {
  const key = String(model ?? "").toLowerCase().replace(/\(.*?\)|\[.*?\]/g, "").trim().replace(/\s+/g, "-");
  return PRICES[key] ?? PRICES[key.replace(/\./g, "-")] ?? null;
}

/** One call's cost in USD, split into fresh input, cache writes, cache reads and output; the cost the agent
 *  recorded, unsplit; or null when its model has no price. Also the price of one fresh and one cached token. */
export function callCost(c) {
  if (c.cost > 0) return { usd: c.cost, parts: null, fresh: 0, read: 0 };
  const row = priceOf(c.model);
  if (!row) return null;
  const [i, r, o] = row[3] && c.fresh + c.read > row[3].over ? row[3].rates : row;
  const writes = String(c.model).toLowerCase().includes("claude") ? (c.write - c.write1h) * 1.25 + c.write1h * 2 : c.write;
  const parts = { input: (c.fresh - c.write) * i / 1e6, write: writes * i / 1e6, read: c.read * r / 1e6, out: c.out * o / 1e6 };
  const usd = parts.input + parts.write + parts.read + parts.out;
  return { usd, parts, fresh: c.fresh ? (parts.input + parts.write) / c.fresh : i / 1e6, read: r / 1e6 };
}

/** Epoch ms from an ISO time, epoch seconds or epoch ms. */
const when = (v) => (/^\d+$/.test(String(v)) ? (Number(v) < 1e12 ? Number(v) * 1000 : Number(v)) : Date.parse(v));

/** A provider's weekly limit as a reading `[at, percent 0–100, resets ms]`, or null: the account-wide window,
 *  not a per-model one ("Weekly · Opus"). */
export function weeklyReading(limits, now = Date.now()) {
  const w = primary(limits).find((l) => l.bar !== false && durationOf(l) === 7 * 86_400 && !String(l.label).includes("·")
    && Number.isFinite(l.percent) && Number.isFinite(Date.parse(l.resets_at ?? "")) && !isExpired(l, now));
  return w ? [now, Math.round(w.percent * 1000) / 10, Date.parse(w.resets_at)] : null;
}

/** The kept readings with a new one added when it says something new, trimmed to eight days. The same list
 *  (unchanged) when there's nothing to add, so the caller can skip writing it. */
export function addReading(list, reading, now = Date.now()) {
  const last = list?.[list.length - 1];
  if (!reading || (last && last[1] === reading[1] && Math.abs(last[2] - reading[2]) < SAME_WINDOW)) return list;
  return [...(list ?? []).filter((r) => r[0] >= now - 8 * DAY), reading];
}

/** Share of the weekly limit used on each day, from readings `[at, percent, resets]`: each rise over the
 *  highest reading so far in its window counts on the day it was seen. A later window's first reading counts
 *  in full (its reset was seen); a reading of an older window after it (a sub-agent's copy of old history) and
 *  the very first reading (a baseline, nothing seen before it) count nothing. A day with no reading is null. */
export function dailyShare(readings, days) {
  const share = Object.fromEntries(days.map((d) => [d, null]));
  let reset = null, high = 0;
  for (const [at, pct, resets] of [...readings].sort((a, b) => a[0] - b[0])) {
    const d = todayUtc(at);
    let rise = 0;
    if (reset === null) [reset, high] = [resets, pct];
    else if (Math.abs(resets - reset) < SAME_WINDOW) {
      rise = Math.max(0, pct - high);
      high = Math.max(high, pct);
    } else if (resets > reset) [rise, reset, high] = [pct, resets, pct];
    else continue;
    if (d in share) share[d] = (share[d] ?? 0) + rise;
  }
  return days.map((d) => share[d]);
}

/** Lines from `helpers/turns.sh` as sessions of model calls, prompts and weekly readings. A reply Claude wrote
 *  as several lines (one per block) is one call: the largest numbers and every tool. */
export function parseTurns(text) {
  const sessions = new Map(), prompts = [], readings = [];
  for (const line of String(text ?? "").split("\n")) {
    const f = line.split("\t");
    if (f[0] === "P" && f.length >= 3) {
      const t = when(f[2]);
      if (Number.isFinite(t)) prompts.push(t);
    } else if (f[0] === "L" && f.length >= 4) {
      const t = when(f[1]), pct = Number(f[2]), resets = when(f[3]);
      if (Number.isFinite(t) && Number.isFinite(pct) && resets > 0) readings.push([t, pct, resets]);
    } else if (f[0] === "T" && f.length >= 9) {
      const [, session, id, time, model, fresh, read, out, project, tools = "", write, write1h, cost] = f;
      const t = when(time);
      if (!Number.isFinite(t)) continue;
      const call = { t, model, fresh: Number(fresh) || 0, read: Number(read) || 0, out: Number(out) || 0, project,
        tools: tools.split("\x1f").map((s) => s.trim()).filter(Boolean), agg: id === "*",
        write: Number(write) || 0, write1h: Number(write1h) || 0, cost: Number(cost) || 0 };
      const list = sessions.get(session) ?? [];
      const same = id && id !== "*" ? list.find((c) => c.id === id) : null;
      if (same) {
        for (const k of ["fresh", "read", "out", "write", "write1h", "cost"]) same[k] = Math.max(same[k], call[k]);
        same.tools.push(...call.tools);
      } else list.push({ ...call, id });
      sessions.set(session, list);
    }
  }
  for (const list of sessions.values()) list.sort((a, b) => a.t - b.t);
  return { sessions, prompts, readings };
}

/** A tool call as the popup names it: a command as typed, a file by its name. */
export function toolName(tool) {
  const [name, ...rest] = String(tool).split(" ");
  const arg = rest.join(" ").trim();
  if (!arg) return name;
  // A path (the helper keeps its end) by its file name; anything else (a command, `F=/a/b/`) as typed.
  const file = !/[\s=]/.test(arg) && arg.includes("/") && arg.replace(/\/+$/, "").split("/").pop();
  return file ? `${name} ${file}` : arg.slice(0, 32);
}

/** The last seven days of one provider, for the popup, in USD at API prices (`callCost`): each day's cost,
 *  tokens (input not read from cache, plus output), prompts and share of the weekly limit; what the money paid
 *  for (fresh input, cache writes, cache reads, output); three costs to act on; and the costliest sessions.
 *  - Long contexts: the cost of calls with over LONG_CONTEXT tokens of context.
 *  - Tool output: what a tool's output cost as it came in (the call after the tool ran, at that call's fresh
 *    price) plus every later call that read it again from cache, until the session ended or compacted (its
 *    context fell by half). By tool.
 *  - Cache misses: a call that sent more than half of the previous call's context again, uncached; what that
 *    cost over reading it from cache. Idle when it came after the cache's lifetime, else rewritten (a
 *    compaction, a model switch, edited context).
 *  Calls with no price count as unpriced. Aggregated calls (Grok sums a prompt's calls) have no per-call
 *  context: no misses or tool output for them. */
export function insights(text, history = [], now = Date.now()) {
  const { sessions, prompts, readings } = parseTurns(text);
  const start = weekStartUtc(now);
  const days = Array.from({ length: 7 }, (_, i) => todayUtc(start + i * DAY));
  const byDay = Object.fromEntries(days.map((d) => [d, { tokens: 0, usd: 0, prompts: 0 }]));
  for (const t of prompts) if (byDay[todayUtc(t)]) byDay[todayUtc(t)].prompts++;
  let usd = 0, agg = false;
  const parts = { input: 0, write: 0, read: 0, out: 0, recorded: 0 };
  const unpriced = { calls: 0, tokens: 0 };
  const long = { usd: 0, calls: 0 };
  const miss = { usd: 0, idle: 0, rewritten: 0 };
  const tools = new Map();
  const costly = [];
  for (const list of sessions.values()) {
    const s = { project: "", day: "", turns: 0, tokens: 0, usd: 0, priced: false, input: 0, compactions: 0 };
    let carried = [];
    list.forEach((c, i) => {
      const ctx = c.fresh + c.read;
      const prev = i ? list[i - 1] : null;
      const pctx = prev ? prev.fresh + prev.read : 0;
      const counted = c.t >= start && c.t < start + WEEK;
      const cost = callCost(c);
      if (prev && !c.agg && pctx > 20_000 && ctx < pctx / 2) {
        carried = [];
        if (counted) s.compactions++;
      }
      if (counted) {
        const day = byDay[todayUtc(c.t)];
        day.tokens += c.fresh + c.out;
        agg ||= c.agg;
        if (cost) {
          usd += cost.usd;
          day.usd += cost.usd;
          if (cost.parts) for (const k of ["input", "write", "read", "out"]) parts[k] += cost.parts[k];
          else parts.recorded += cost.usd;
          if (ctx > LONG_CONTEXT) [long.usd, long.calls] = [long.usd + cost.usd, long.calls + 1];
          // Every tool output still in the context is read again by this call.
          for (const x of carried) x.tool.usd += x.size * cost.read;
          s.usd += cost.usd;
          s.priced = true;
        } else {
          unpriced.calls++;
          unpriced.tokens += ctx + c.out;
        }
        // The folder the session started in: Claude's `cwd` follows each `cd`, and the start is the shortest.
        if (c.project && (!s.project || c.project.length < s.project.length)) s.project = c.project;
        s.day = todayUtc(c.t);
        s.turns++;
        s.tokens += c.fresh + c.out;
        s.input += ctx;
      }
      if (!prev || c.agg) return;
      const added = Math.max(0, ctx - pctx);
      const resent = c.fresh - added;
      if (counted && resent > pctx / 2 && pctx > 2_000) {
        if (cost?.parts) miss.usd += resent * (cost.fresh - cost.read);
        if (c.t - prev.t > cacheLife(prev)) miss.idle++;
        else miss.rewritten++;
      }
      const grown = ctx - pctx - prev.out;
      if (prev.tools.length && grown > 0) {
        const size = grown / prev.tools.length;
        for (const t of prev.tools) {
          const name = t.split(" ")[0];
          const tool = tools.get(name) ?? { name, usd: 0 };
          tools.set(name, tool);
          if (counted && cost?.parts) tool.usd += size * cost.fresh;
          carried.push({ tool, size });
        }
      }
    });
    if (s.turns) costly.push(s);
  }
  const shares = dailyShare([...history, ...readings], days);
  const top = [...tools.values()].filter((x) => x.usd > 0).sort((a, b) => b.usd - a.usd);
  return {
    days: days.map((d, i) => ({ d, ...byDay[d], pct: shares[i] })),
    usd, parts, unpriced, agg, long, miss,
    tool: { usd: top.reduce((n, x) => n + x.usd, 0), top: top.slice(0, 3) },
    sessions: costly.sort((a, b) => b.usd - a.usd || b.tokens - a.tokens).slice(0, 3).map((s) => ({
      project: s.project.split("/").filter(Boolean).pop() ?? "", day: s.day, turns: s.turns, tokens: s.tokens,
      usd: s.priced ? s.usd : null, context: Math.round(s.input / s.turns), compactions: s.compactions,
    })),
  };
}

/** "$93", "$4.8", "$0.33": by hand, since Herdr's runtime has no Intl. */
export const money = (x) => `$${x >= 10 ? Math.round(x) : x >= 1 ? x.toFixed(1).replace(/\.0$/, "") : x.toFixed(2)}`;

const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
/** "Tue": a UTC day's weekday, by hand (no Intl). */
export const weekday = (d) => WEEKDAYS[new Date(`${d}T00:00:00Z`).getUTCDay()];

// --- All -----------------------------------------------------------------------------------

/** One agent's usage, or null when there is nothing to say. Tokens and prompts only where known. */
export function usage({ plan, model, limits, tokens, prompts, cost, week, month, week_tokens, week_prompts, spend, reset }) {
  if (!tokens && !prompts && !limits?.length && !plan && !model) return null;
  const reset_note = resetNote(reset);
  return {
    tier_label: plan ?? model ?? null,
    limits: limits ?? [],
    ...(reset_note && { reset_note }),
    ...(tokens != null && { today_tokens: tokens }),
    ...(prompts != null && { today_prompts: prompts }),
    // Dollars spent today, where the source records it and it's more than nothing (subscriptions record 0).
    ...(cost > 0 && { today_cost: cost }),
    // OpenRouter's spend this week and this month, beside today's.
    ...(week > 0 && { week_cost: week }),
    ...(month > 0 && { month_cost: month }),
    // Token spend over seven days, for OpenCode and Pi (limits providers have no week total).
    ...(week_tokens != null && { week_tokens }),
    ...(week_prompts != null && { week_prompts }),
    // A provider with no limits at all: the bar shows its tokens, not a dash.
    ...(spend && { spend: true }),
  };
}

/** A new read merged with the cached entry `{ at, usage, limitsAt }`: a provider that didn't answer
 *  keeps its last limits (and when they were read). */
export function merge(old, fresh, now = Date.now()) {
  const has = (u) => Boolean(u?.limits?.length);
  if (!fresh) return { at: now, usage: old?.usage ?? null, limitsAt: old?.limitsAt ?? null };
  if (has(fresh)) return { at: now, usage: fresh, limitsAt: now };
  if (old?.limitsAt && has(old.usage)) {
    return { at: now, usage: { ...fresh, limits: old.usage.limits }, limitsAt: old.limitsAt };
  }
  return { at: now, usage: fresh, limitsAt: null };
}

/** The cached usage as it may be shown now: a window whose reset has passed is marked expired (shown as `—`,
 *  never as a guessed 0%), a reading over 15 minutes old is marked stale, and a failed read keeps its last
 *  good numbers, dimmed. */
export function shown(entry, provider, now = Date.now()) {
  if (!entry?.usage) return null;
  const limits = (entry.usage.limits ?? [])
    .filter((l) => Number.isFinite(l.percent))
    .map((l) => (isExpired(l, now) ? { ...l, expired: true } : l));
  const at = typeof entry.limitsAt === "number" ? entry.limitsAt : entry.at;
  const age = typeof at === "number" ? now - at : 0;
  return { ...entry.usage, limits, stale: age >= STALE, failed: Boolean(entry.failed), error: entry.error ?? null };
}

/** The limits that make the headline: all but Antigravity's secondary tiers. */
export const primary = (limits) => (limits ?? []).filter((l) => l.primary !== false);
/** The limits on the status bar: the headline ones, but not extra usage or credits, which only matter in the popup. */
export const onBar = (limits) => primary(limits).filter((l) => l.bar !== false);

/** The highest share used among the primary limits, or null. An expired window isn't a reading. */
export function highestPercent(limits) {
  const counted = primary(limits).filter((l) => !l.expired);
  return counted.length ? Math.max(...counted.map((l) => Math.min(Math.max(l.percent, 0), 1))) : null;
}

/** Split "Weekly · Opus" into its window and the model it applies to. */
const labelParts = (label) => {
  const [base, ...rest] = String(label ?? "").split("·").map((s) => s.trim());
  return { base, suffix: rest.join(" · ") };
};
const withSuffix = (short, suffix) => (suffix ? `${short} ${suffix}` : short);

/** A limit's label for the status bar: "5h", "7d", "30d", or the label itself; a scoped window keeps its model. */
export function shortLabel(label) {
  const { base, suffix } = labelParts(label);
  if (/5[- ]?h(our)?\b/i.test(base)) return withSuffix("5h", suffix);
  if (/weekly|7-day/i.test(base)) return withSuffix("7d", suffix);
  if (/monthly/i.test(base)) return withSuffix("30d", suffix);
  const m = /^(\d+)-(hour|minute) window$/.exec(base);
  return m ? withSuffix(`${m[1]}${m[2][0]}`, suffix) : String(label ?? "");
}

/** A limit's label in the popup: the same words for the same window whichever provider names it
 *  ("Session (5-hour)", "5-hour" → "5-hour"; "Weekly (7-day)", "Weekly SuperGrok Limit" → "Weekly"). */
export function longLabel(label) {
  const { base, suffix } = labelParts(label);
  const withLongSuffix = (long) => (suffix ? `${long} · ${suffix}` : long);
  if (/5-hour|session/i.test(base)) return withLongSuffix("5-hour");
  if (/weekly|7-day/i.test(base)) return withLongSuffix("Weekly");
  if (/monthly/i.test(base)) return withLongSuffix("Monthly");
  return String(label ?? "");
}

/** Antigravity's Claude and GPT tiers (its secondary limits) as one row: the most used one's share and reset,
 *  and each window's share left as its detail ("5h 80% · 7d 90%"). Null when there are none. */
export function otherModels(limits) {
  const live = (limits ?? []).filter((l) => !l.expired);
  if (!live.length) return null;
  const most = live.reduce((a, b) => (b.percent > a.percent ? b : a));
  const left = (l) => Math.round((1 - Math.min(Math.max(l.percent, 0), 1)) * 100);
  return {
    label: "Claude & GPT",
    percent: most.percent,
    resets_at: most.resets_at ?? null,
    detail: live.length > 1 ? live.map((l) => `${shortLabel(l.label)} ${left(l)}%`).join(" · ") : null,
  };
}

/** The theme token for a share used: as herdr-mobile colours it. */
export const tone = (used) => (used == null ? "muted" : used >= 0.9 ? "blocked" : used >= 0.75 ? "working" : "done");

/** "in 2h 13m", as herdr-mobile says when a limit resets. */
export function resetsIn(at, now = Date.now()) {
  const ms = Date.parse(at) - now;
  if (Number.isNaN(ms)) return at;
  if (ms < 0) return "shortly";
  const mins = Math.floor(ms / 60_000), hours = Math.floor(mins / 60);
  if (hours >= 24) return `in ${Math.floor(hours / 24)}d ${hours % 24}h`;
  if (hours > 0) return mins % 60 ? `in ${hours}h ${mins % 60}m` : `in ${hours}h`;
  return mins > 0 ? `in ${mins}m` : "in < 1m";
}

/** 1.2k, 3.4M: by hand, since Herdr's runtime has no Intl. */
export function formatTokens(n) {
  for (const [div, unit] of [[1e9, "B"], [1e6, "M"], [1e3, "k"]]) if (n >= div) return `${(n / div).toFixed(1)}${unit}`;
  return String(n);
}
