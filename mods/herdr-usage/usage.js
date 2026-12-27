// How an account's usage is shown: its labels, colours and times. The `herdr-usage` binary (src/) reads it.
// Nothing here imports Herdr, so `node --test` covers it.

/** Read an agent again after this long. */
export const CACHE_TTL = 30_000;
/** A reading older than this is dimmed: it may no longer be true. It stays until a new one lands. */
export const STALE = 15 * 60_000;
/** The provider an agent's name or app belongs to, or null. In parse.rs's order. */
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
// --- Insights: where the money went --------------------------------------------------------

/** The providers whose transcripts record every model call's tokens, so the popup can show insights. */
export const INSIGHTS = ["claude", "codex", "grok", "opencode", "antigravity"];
/** A call whose context is over this many tokens is a long one. */
export const LONG_CONTEXT = 200_000;
/** "$93", "$4.8", "$0.33": by hand, since Herdr's runtime has no Intl. */
export const money = (x) => `$${x >= 10 ? Math.round(x) : x >= 1 ? x.toFixed(1).replace(/\.0$/, "") : x.toFixed(2)}`;

const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
/** "Tue": a UTC day's weekday, by hand (no Intl). */
export const weekday = (d) => WEEKDAYS[new Date(`${d}T00:00:00Z`).getUTCDay()];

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
