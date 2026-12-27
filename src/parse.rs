//! What each provider's answers and transcripts say, as limits and today's numbers. No input or output here:
//! `sources.rs` reads, this parses.

use crate::time;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

pub const PROVIDERS: [(&str, &str); 11] = [
    ("claude", "Claude"),
    ("codex", "Codex"),
    ("antigravity", "Antigravity"),
    ("grok", "Grok"),
    ("opencode", "OpenCode"),
    ("copilot", "Copilot"),
    ("cursor", "Cursor"),
    ("openrouter", "OpenRouter"),
    ("deepseek", "DeepSeek"),
    ("pi", "Pi"),
    ("amp", "Amp"),
];

const HOURS_5: i64 = 5 * 3600;
const DAYS_7: i64 = 7 * 86_400;

/// The provider an agent's name or app belongs to.
pub fn provider_of(name: &str) -> Option<&'static str> {
    let n = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    Some(match () {
        _ if has(&["claude", "anthropic"]) => "claude",
        _ if has(&["codex", "openai", "gpt"]) => "codex",
        _ if n == "agy" || has(&["antigravity", "gemini"]) => "antigravity",
        _ if has(&["grok"]) => "grok",
        _ if has(&["opencode"]) => "opencode",
        _ if has(&["copilot", "github"]) => "copilot",
        _ if has(&["cursor"]) => "cursor",
        _ if has(&["openrouter"]) => "openrouter",
        _ if has(&["deepseek"]) => "deepseek",
        _ if n == "pi" || n.starts_with("pi-") => "pi",
        _ if n == "amp" || n.starts_with("amp-") => "amp",
        _ => return None,
    })
}

// --- Small JSON helpers ------------------------------------------------------------------------

pub fn json_of(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}
/// A count, 0 when absent.
pub fn count(v: &Value) -> u64 {
    v.as_u64().or_else(|| v.as_f64().map(|f| f.max(0.0) as u64)).unwrap_or(0)
}
/// The first of `keys` that `v` has and isn't null.
fn first<'a>(v: &'a Value, keys: &[&str]) -> &'a Value {
    keys.iter().map(|k| &v[*k]).find(|x| !x.is_null()).unwrap_or(&Value::Null)
}
fn string(v: &Value) -> Option<String> {
    v.as_str().map(String::from)
}
/// A value as text: a string without its quotes.
fn text(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), String::from)
}
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}
fn plan(raw: &Value) -> Option<String> {
    let s = raw.as_str()?;
    Some(capital(s.strip_prefix("claude_").unwrap_or(s))).filter(|s| !s.is_empty())
}
fn entries(v: &Value) -> impl Iterator<Item = (&String, &Value)> {
    v.as_object().into_iter().flatten()
}
fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// The model named by the latest entry.
#[derive(Default)]
struct Latest {
    model: Option<String>,
    at: String,
}
impl Latest {
    fn see(&mut self, model: Option<&str>, at: &str) {
        if let Some(m) = model.filter(|_| self.model.is_none() || self.at.as_str() < at) {
            self.model = Some(m.into());
            self.at = at.into();
        }
    }
}

/// Today's numbers from an agent's transcripts.
#[derive(Default, Debug, PartialEq)]
pub struct Stats {
    pub tokens: u64,
    pub prompts: u64,
    pub model: Option<String>,
}

/// One reading of a provider.
#[derive(Default)]
pub struct Reading {
    pub plan: Option<String>,
    pub model: Option<String>,
    pub limits: Vec<Value>,
    pub tokens: Option<u64>,
    pub prompts: Option<u64>,
    pub cost: f64,
    pub week_cost: f64,
    pub month_cost: f64,
    pub week_tokens: Option<u64>,
    pub week_prompts: Option<u64>,
    /// A provider with no limits at all: its tokens are the headline.
    pub spend: bool,
    pub reset: Value,
}

impl Reading {
    /// The `usage` clients show, or None when there is nothing to say. Tokens and prompts only where known.
    pub fn json(self) -> Option<Value> {
        let none = |n: Option<u64>| n.unwrap_or(0) == 0;
        if none(self.tokens) && none(self.prompts) && self.limits.is_empty() && self.plan.is_none() && self.model.is_none() {
            return None;
        }
        let mut u = Map::new();
        u.insert("tier_label".into(), json!(self.plan.or(self.model)));
        u.insert("limits".into(), json!(self.limits));
        if let Some(note) = reset_note(&self.reset) {
            u.insert("reset_note".into(), json!(note));
        }
        for (k, n) in [("today_tokens", self.tokens), ("today_prompts", self.prompts), ("week_tokens", self.week_tokens), ("week_prompts", self.week_prompts)] {
            if let Some(n) = n {
                u.insert(k.into(), json!(n));
            }
        }
        // Subscriptions record a cost of 0.
        for (k, usd) in [("today_cost", self.cost), ("week_cost", self.week_cost), ("month_cost", self.month_cost)] {
            if usd > 0.0 {
                u.insert(k.into(), json!(usd));
            }
        }
        if self.spend {
            u.insert("spend".into(), json!(true));
        }
        Some(Value::Object(u))
    }
}

/// "1 limit reset available · expires 22 Oct".
fn reset_note(reset: &Value) -> Option<String> {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let n = count(&reset["count"]);
    if n == 0 {
        return None;
    }
    let until = reset["until"].as_str().and_then(time::parse).map(|ms| {
        let (_, m, d) = time::civil(ms);
        format!(" · expires {d} {}", MONTHS[m as usize - 1])
    });
    Some(format!("{n} limit reset{} available{}", if n == 1 { "" } else { "s" }, until.unwrap_or_default()))
}

/// A window's length in seconds, from the limit or its label. A calendar month has no fixed length.
pub fn duration_of(limit: &Value) -> Option<i64> {
    if let Some(s) = limit["duration_s"].as_f64() {
        return Some(s as i64);
    }
    let l = limit["label"].as_str()?.to_lowercase();
    if ["5h", "5 h", "5-h", "session"].iter().any(|w| l.contains(w)) {
        Some(HOURS_5)
    } else if l.contains("weekly") || l.contains("7-day") {
        Some(DAYS_7)
    } else {
        None
    }
}

/// The limits another tool's usage file lists.
pub fn listed(json: &Value) -> Vec<Value> {
    // A "Session Token" is the login's expiry, not a quota.
    items(&json["limits"]).filter(|l| l["label"] != "Session Token").cloned().collect()
}

/// Another tool's usage file as `{ plan, limits }`, its plan also under `alt`.
pub fn generic_cache(json: &Value, alt: &[&str]) -> Value {
    let keys: Vec<&str> = ["tierLabel"].iter().chain(alt).copied().collect();
    json!({ "plan": first(json, &keys), "limits": listed(json) })
}

/// A key file's key: `{ "key": … }`, or the file's text itself.
pub fn key_from(text: &str) -> Option<String> {
    match json_of(text) {
        Some(v @ (Value::Object(_) | Value::Array(_))) => string(&v["key"]),
        _ => Some(text.trim().to_string()).filter(|s| !s.is_empty()),
    }
}

// --- Claude Code -------------------------------------------------------------------------------

pub fn claude_stats<'a>(lines: impl Iterator<Item = &'a str>, today: &str) -> Stats {
    let (mut s, mut latest, mut seen) = (Stats::default(), Latest::default(), HashSet::new());
    for e in lines.filter_map(json_of) {
        let at = e["timestamp"].as_str().unwrap_or("");
        if !at.starts_with(today) {
            continue;
        }
        let m = &e["message"];
        if e["type"] == "user" {
            if e["isMeta"] != true && is_typed(&m["content"]) {
                s.prompts += 1;
            }
        } else if e["type"] == "assistant" {
            // A reply is written once per content block, each with the whole reply's usage.
            if let Some(id) = m["id"].as_str().filter(|id| !id.is_empty())
                && !seen.insert(id.to_string())
            {
                continue;
            }
            let u = &m["usage"];
            s.tokens += count(&u["input_tokens"]) + count(&u["output_tokens"]) + count(&u["cache_creation_input_tokens"]);
            latest.see(m["model"].as_str().filter(|m| !m.starts_with('<')), at);
        }
    }
    s.model = latest.model;
    s
}

/// Whether a user message's content is what a person typed (a string, or blocks such as a pasted image), not a
/// tool's result.
pub fn is_typed(content: &Value) -> bool {
    content.is_string() || content.as_array().is_some_and(|c| !c.is_empty() && c.iter().all(|b| b["type"] != "tool_result"))
}

/// The OAuth token and plan in `~/.claude/.credentials.json`.
pub fn claude_login(creds: &Value) -> Option<(String, Option<String>)> {
    let oauth = first(creds, &["claudeAiOauth"]);
    let oauth = if oauth.is_null() { creds } else { oauth };
    Some((string(&oauth["accessToken"])?, plan(first(oauth, &["subscriptionType", "rateLimitTier"]))))
}

fn claude_label(limit: &Value) -> (String, i64) {
    let scope = first(&limit["scope"]["model"], &["display_name"]).as_str().or(limit["scope"]["surface"].as_str());
    if limit["kind"].as_str().unwrap_or("").contains("session") {
        ("Session (5-hour)".into(), HOURS_5)
    } else {
        (scope.map_or("Weekly (7-day)".into(), |s| format!("Weekly · {s}")), DAYS_7)
    }
}

/// Limits from Anthropic's usage endpoint or the claude CLI's reply; none when it refused.
pub fn claude_limits(resp: &Value) -> Vec<Value> {
    if items(&resp["limits"]).next().is_some() {
        return items(&resp["limits"])
            .filter_map(|l| {
                let (label, duration) = claude_label(l);
                Some(json!({ "label": label, "percent": l["percent"].as_f64()? / 100.0, "resets_at": l["resets_at"], "duration_s": duration }))
            })
            .collect();
    }
    [
        ("five_hour", "Session (5-hour)", HOURS_5),
        ("seven_day", "Weekly (7-day)", DAYS_7),
        ("seven_day_opus", "Weekly · Opus", DAYS_7),
        ("seven_day_sonnet", "Weekly · Sonnet", DAYS_7),
    ]
    .iter()
    .filter_map(|(key, label, duration)| {
        let w = &resp[*key];
        Some(json!({ "label": label, "percent": w["utilization"].as_f64()? / 100.0, "resets_at": w["resets_at"], "duration_s": duration }))
    })
    .collect()
}

/// The claude CLI's `get_usage` reply as `{ plan, limits }`.
pub fn claude_cli(reply: &Value) -> Option<Value> {
    let res = &reply["response"];
    let limits = claude_limits(&res["response"]["rate_limits"]);
    (res["subtype"] == "success" && !limits.is_empty())
        .then(|| json!({ "plan": plan(&res["response"]["subscription_type"]), "limits": limits }))
}

/// Claude's extra usage (paying past the limits), when it's on. Amounts come in minor units.
pub fn claude_extra(resp: &Value) -> Option<Value> {
    let x = &resp["extra_usage"];
    if x["is_enabled"] != true {
        return None;
    }
    let places = x["decimal_places"].as_u64().unwrap_or(2).min(8) as usize;
    let currency = x["currency"].as_str().unwrap_or("USD");
    let money = |n: f64| format!("{:.places$} {currency}", n / 10f64.powi(places as i32));
    let used = x["used_credits"].as_f64().unwrap_or(0.0);
    let cap = x["monthly_limit"].as_f64().filter(|l| *l > 0.0);
    Some(match x["utilization"].as_f64().map(|u| u / 100.0).or(cap.map(|c| used / c)) {
        None => json!({ "label": "Extra usage", "percent": 0, "title": format!("{} used", money(used)), "bar": false }),
        Some(p) => json!({ "label": "Extra usage", "percent": p, "detail": cap.map(|c| format!("{} of {}", money(used), money(c))), "bar": false }),
    })
}

/// The usage-limit resets Claude offers, how many are left and the earliest expiry. Anthropic keeps them under a
/// codename, `cedar_ember`, one grant per campaign.
pub fn claude_reset(resp: &Value, now: i64) -> Value {
    let ends = |g: &Value| g["ends_at"].as_str().and_then(time::parse);
    let live: Vec<&Value> = items(&resp["cedar_ember"]["grants"])
        .filter(|g| count(&g["resets_left"]) > 0 && (g["ends_at"].is_null() || ends(g).is_some_and(|e| e > now)))
        .collect();
    if live.is_empty() {
        return Value::Null;
    }
    json!({ "count": live.iter().map(|g| count(&g["resets_left"])).sum::<u64>(), "until": live.iter().filter_map(|g| ends(g)).min().map(time::iso) })
}

/// Claude's limits from another tool's usage file, whose rows may have a kind for a label.
pub fn claude_cache(json: &Value) -> Value {
    let limits: Vec<Value> = listed(json)
        .into_iter()
        .map(|mut l| {
            let (label, duration) = if l["label"].is_string() { (text(&l["label"]), duration_of(&l)) } else { let (a, b) = claude_label(&l); (a, Some(b)) };
            if let (Some(o), Some(d)) = (l.as_object_mut(), duration) {
                o.insert("label".into(), json!(label));
                o.insert("duration_s".into(), json!(d));
            }
            l
        })
        .collect();
    json!({ "plan": first(json, &["tierLabel", "tier_label"]), "limits": limits })
}

// --- Codex -------------------------------------------------------------------------------------

/// Today's numbers and the rate limits and credits the logs last recorded.
#[derive(Default)]
pub struct CodexLogs {
    pub stats: Stats,
    pub windows: Value,
    pub credits: Value,
    sessions: HashMap<String, u64>,
    latest: Latest,
    groups_at: HashMap<String, String>,
}

impl CodexLogs {
    pub fn line(&mut self, file: &str, line: &str, today: &str) {
        let Some(e) = json_of(line) else { return };
        let at = e["timestamp"].as_str().unwrap_or("");
        let p = &e["payload"];
        let kind = p["type"].as_str().unwrap_or("");
        if e["type"] == "turn_context" {
            self.latest.see(p["model"].as_str(), at);
            self.stats.model = self.latest.model.clone();
        } else if e["type"] == "event_msg" && kind == "token_count" {
            if let Some(total) = p["info"]["total_token_usage"]["total_tokens"].as_u64().filter(|_| at.starts_with(today)) {
                // A session's tokens are its last total.
                self.sessions.insert(file.into(), total);
                self.stats.tokens = self.sessions.values().sum();
            }
            let rl = &p["rate_limits"];
            if rl.is_object() {
                let id = codex_id(rl);
                if self.groups_at.get(&id).is_none_or(|seen| seen.as_str() < at) {
                    self.groups_at.insert(id.clone(), at.into());
                    if self.windows.is_null() {
                        self.windows = json!({});
                    }
                    self.windows[id] = rl.clone();
                }
                if !rl["credits"].is_null() {
                    self.credits = rl["credits"].clone();
                }
            }
        } else if e["type"] == "event_msg" && matches!(kind, "user_message" | "task_started") && at.starts_with(today) {
            self.stats.prompts += 1;
        }
    }
}

fn codex_id(group: &Value) -> String {
    first(group, &["limit_id", "limitId"]).as_str().unwrap_or("codex").into()
}

/// The token and account in `~/.codex/auth.json`.
pub fn codex_login(auth: &Value) -> Option<(String, String)> {
    let t = &auth["tokens"];
    Some((string(&t["access_token"])?, string(&t["account_id"]).unwrap_or_default()))
}

/// Codex's usage endpoint's answer as `{ plan, windows, credits, reset }`, its windows by model group.
pub fn codex_live(resp: &Value) -> Option<Value> {
    let mut windows = Map::new();
    let by_id = first(resp, &["rate_limits_by_limit_id", "rateLimitsByLimitId"]);
    if by_id.is_object() {
        windows.extend(entries(by_id).map(|(k, v)| (k.clone(), v.clone())));
    } else if resp["rate_limit"].is_object() {
        windows.insert(codex_id(&resp["rate_limit"]), resp["rate_limit"].clone());
    }
    for e in items(&resp["additional_rate_limits"]).filter(|e| e.is_object()) {
        let id = first(e, &["limit_id", "limitId", "limit_name", "limitName"]).as_str().unwrap_or("extra");
        // Its windows may be one level down, beside the group's name.
        let mut group = if e["rate_limit"].is_object() { e["rate_limit"].clone() } else { e.clone() };
        group["limit_name"] = first(e, &["limit_name", "limitName"]).clone();
        windows.insert(id.into(), group);
    }
    if windows.is_empty() {
        return None;
    }
    let resets = count(&resp["rate_limit_reset_credits"]["available_count"]);
    Some(json!({ "plan": plan(&resp["plan_type"]), "windows": windows, "credits": resp["credits"],
        "reset": if resets > 0 { json!({ "count": resets }) } else { Value::Null } }))
}

/// The codex app-server's `account/rateLimits/read` reply, as [`codex_live`] gives it.
pub fn codex_rpc(reply: &Value) -> Option<Value> {
    let r = &reply["result"];
    let main = &r["rateLimits"];
    let windows = if r["rateLimitsByLimitId"].is_object() {
        r["rateLimitsByLimitId"].clone()
    } else if main.is_object() {
        json!({ codex_id(main): main })
    } else {
        return None;
    };
    let any = |key: &str| if main[key].is_null() { entries(&windows).next().map_or(Value::Null, |(_, g)| g[key].clone()) } else { main[key].clone() };
    let c = any("credits");
    let resets = count(first(&r["rateLimitResetCredits"], &["availableCount", "available_count"]));
    Some(json!({ "plan": plan(&any("planType")),
        "credits": if c.is_null() { Value::Null } else { json!({ "has_credits": c["hasCredits"] == true, "unlimited": c["unlimited"] == true, "balance": c["balance"] }) },
        "reset": if resets > 0 { json!({ "count": resets }) } else { Value::Null },
        "windows": windows }))
}

/// The last rate limits a Codex log line recorded, as [`codex_live`] gives them.
pub fn codex_snapshot(line: &Value) -> Option<Value> {
    let rl = &line["payload"]["rate_limits"];
    rl.is_object().then(|| json!({ "plan": plan(first(rl, &["plan_type", "planType"])), "windows": { codex_id(rl): rl }, "credits": null, "reset": null }))
}

pub fn codex_credits(c: &Value) -> Option<Value> {
    let title = || if c["unlimited"] == true { "Unlimited".into() } else { format!("{} left", if c["balance"].is_null() { "0".into() } else { text(&c["balance"]) }) };
    (c["has_credits"] == true).then(|| json!({ "label": "Credits", "percent": 0, "title": title(), "bar": false }))
}

/// Codex's windows as limits, one per window per model group. Its three sources spell the same fields differently.
pub fn codex_limits(windows: &Value, now: i64) -> Vec<Value> {
    let mut limits = Vec::new();
    for (id, g) in entries(windows) {
        let name = (id != "codex").then(|| first(g, &["limit_name", "limitName"]).as_str().unwrap_or(id));
        for keys in [["primary", "primary_window"], ["secondary", "secondary_window"]] {
            let w = first(g, &keys);
            let Some(used) = first(w, &["used_percent", "usedPercent"]).as_f64() else { continue };
            let mins = first(w, &["window_minutes", "windowDurationMins"]).as_f64().or(w["limit_window_seconds"].as_f64().map(|s| s / 60.0)).map(|m| m as i64);
            let base = match mins {
                None => "Rate limit".into(),
                Some(10_080) => "Weekly (7-day)".into(),
                Some(43_200) => "Monthly".into(),
                Some(m) if m % 60 == 0 => format!("{}-hour window", m / 60),
                Some(m) => format!("{m}-minute window"),
            };
            let label = match name {
                None => base,
                Some(n) if mins == Some(10_080) => format!("Weekly · {n}"),
                Some(n) => format!("{base} · {n}"),
            };
            let at = first(w, &["resets_at", "resetsAt", "reset_at"]);
            let resets = string(at)
                .or_else(|| at.as_f64().map(|s| time::iso((s * 1000.0) as i64)))
                .or_else(|| w["resets_in_seconds"].as_f64().map(|s| time::iso(now + (s * 1000.0) as i64)));
            let mut l = json!({ "label": label, "percent": used / 100.0, "resets_at": resets });
            if let Some(m) = mins {
                l["duration_s"] = json!(m * 60);
            }
            limits.push(l);
        }
    }
    limits
}

// --- Antigravity / Gemini CLI ------------------------------------------------------------------

/// The model a `Model Selection` change in an Antigravity prompt switched to.
pub fn antigravity_model(content: &str) -> Option<String> {
    let rest = content.split_once("Model Selection` from ")?.1.split_once(" to ")?.1;
    let end = [". No need", "</", "\n"].iter().filter_map(|s| rest.find(s)).min().unwrap_or(rest.len());
    Some(rest[..end].trim().trim_end_matches('.').to_string()).filter(|m| !m.is_empty())
}

/// Today's numbers from Antigravity CLI transcripts and Gemini CLI chats.
pub fn antigravity_stats<'a>(brain: impl Iterator<Item = &'a str>, chats: impl Iterator<Item = &'a str>, today: &str) -> Stats {
    let (mut s, mut latest) = (Stats::default(), Latest::default());
    for e in brain.filter_map(json_of) {
        let at = e["created_at"].as_str().unwrap_or("");
        if !at.starts_with(today) {
            continue;
        }
        if e["type"] == "USER_INPUT" {
            s.prompts += 1;
            latest.see(e["content"].as_str().and_then(antigravity_model).as_deref(), at);
        }
        s.tokens += count(&e["input_tokens"]) + count(&e["output_tokens"]) + count(&e["cache_read_tokens"]);
    }
    for e in chats.filter_map(json_of) {
        let at = e["timestamp"].as_str().unwrap_or("");
        if !at.starts_with(today) {
            continue;
        }
        if e["type"] == "user" {
            s.prompts += 1;
        } else if e["type"] == "gemini" {
            let t = &e["tokens"];
            s.tokens += count(&t["input"]) + count(&t["output"]) + count(&t["thoughts"]);
            latest.see(e["model"].as_str(), at);
        }
    }
    s.model = latest.model;
    s
}

/// A non-Gemini Antigravity bucket (the Claude / GPT tiers sharing the plan): listed, never the headline.
fn antigravity_is_secondary(label: &str) -> bool {
    let l = label.to_lowercase();
    ["claude", "anthropic", "gpt", "openai", "codex"].iter().any(|w| l.contains(w))
}

/// Limits from `agy -p /usage --output-format json`: the 5-hour bucket before the weekly one.
pub fn antigravity_probe(data: &Value) -> Vec<Value> {
    let mut limits = Vec::new();
    for g in items(&data["command"]["data"]["groups"]) {
        let group = g["name"].as_str().unwrap_or("");
        let mut buckets: Vec<&Value> = items(&g["buckets"]).collect();
        buckets.sort_by_key(|b| match b["window"].as_str() { Some("5h") => 0, Some("weekly") => 1, _ => 2 });
        for b in buckets {
            let used = (1.0 - b["remaining_fraction"].as_f64().unwrap_or(1.0)).clamp(0.0, 1.0);
            let name = b["name"].as_str().unwrap_or("Limit");
            let window = match b["window"].as_str() {
                Some("5h") => Some(("Session (5-hour)", HOURS_5)),
                Some("weekly") => Some(("Weekly (7-day)", DAYS_7)),
                _ => None,
            };
            let label = match window {
                Some((l, _)) if group == "Gemini Models" => l.into(),
                _ if group.is_empty() || group == "Gemini Models" => name.to_string(),
                _ => format!("{group} {name}"),
            };
            let mut l = json!({ "label": label, "percent": (used * 100.0).round() / 100.0, "resets_at": b["reset_time"] });
            if let Some((_, d)) = window {
                l["duration_s"] = json!(d);
            }
            l["primary"] = json!(!antigravity_is_secondary(&format!("{group} {name}")));
            limits.push(l);
        }
    }
    limits
}

/// Marks the headline limits of another tool's usage file, from their labels.
pub fn tag_primary(limits: &mut [Value]) {
    for l in limits.iter_mut().filter(|l| l.is_object() && l["primary"].is_null()) {
        l["primary"] = json!(!antigravity_is_secondary(l["label"].as_str().unwrap_or("")));
    }
}

// --- Grok --------------------------------------------------------------------------------------

/// Grok's `updates.jsonl` stamps a line in ISO, epoch seconds or epoch ms.
pub fn when(v: &Value) -> Option<i64> {
    match v {
        Value::String(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s.parse().ok().map(epoch),
        Value::String(s) => time::parse(s),
        _ => v.as_f64().map(|n| epoch(n as i64)),
    }
}
fn epoch(n: i64) -> i64 {
    if n < 1_000_000_000_000 { n * 1000 } else { n }
}

pub fn grok_stats<'a>(lines: impl Iterator<Item = &'a str>, today: &str) -> Stats {
    let (mut s, mut latest) = (Stats::default(), Latest::default());
    for e in lines.filter_map(json_of) {
        let Some(at) = when(&e["timestamp"]).map(time::iso).filter(|at| at.starts_with(today)) else { continue };
        let update = &e["params"]["update"];
        let u = if update.is_null() { &e["usage"] } else { &update["usage"] };
        if !u.is_object() {
            continue;
        }
        s.prompts += 1;
        s.tokens += count(&u["inputTokens"]) + count(&u["outputTokens"]);
        latest.see(entries(&u["modelUsage"]).next().map(|(k, _)| k.as_str()), &at);
    }
    s.model = latest.model;
    s
}

/// Grok's OAuth key and user in `~/.grok/auth.json`: never an API key, which the billing endpoint doesn't take.
pub fn grok_login(auth: &Value) -> Option<(String, String)> {
    let e = entries(auth).map(|(_, e)| e).find(|e| matches!(e["auth_mode"].as_str().unwrap_or(""), "oidc" | "oauth" | ""))?;
    let key = string(&e["key"]).filter(|k| !k.is_empty() && !k.starts_with("sk-") && !k.starts_with("xai-"))?;
    Some((key, string(&e["user_id"]).unwrap_or_default()))
}

pub fn grok_billing(resp: &Value) -> Option<Value> {
    let end = if resp["currentPeriod"]["end"].is_null() { &resp["billingPeriodEnd"] } else { &resp["currentPeriod"]["end"] };
    let limits: Vec<Value> = resp["creditUsagePercent"].as_f64().into_iter()
        .map(|p| json!({ "label": "Weekly SuperGrok Limit", "percent": p / 100.0, "resets_at": end, "duration_s": DAYS_7 }))
        .collect();
    let plan = first(resp, &["plan", "tier"]);
    (!limits.is_empty() || plan.is_string()).then(|| json!({ "plan": plan, "limits": limits }))
}

/// The plan Grok's settings cache names, in JSON inside JSON.
pub fn grok_tier(cache: &Value) -> Option<String> {
    string(&json_of(cache["payload"].as_str()?)?["settings"]["subscription_tier_display"])
}

pub fn grok_cache(json: &Value) -> Value {
    let snap = &json["snapshot"];
    let limits = match snap["percent"].as_f64() {
        Some(p) if !json["limits"].is_array() => vec![json!({ "label": "Weekly SuperGrok Limit", "percent": p / 100.0, "resets_at": snap["reset_at"] })],
        _ => listed(json),
    };
    json!({ "plan": if json["tierLabel"].is_null() { &snap["plan"] } else { &json["tierLabel"] }, "limits": limits })
}

// --- OpenCode Go -------------------------------------------------------------------------------

/// OpenCode Go's key in one of its auth files.
pub fn opencode_key(auth: &Value) -> Option<String> {
    string(&auth["opencode-go"]["key"]).or_else(|| string(&auth["opencode"]["key"]))
}

/// The three windows of `GET /zen/go/v1/usage`. One that's `rate-limited` says so on its row.
pub fn opencode_limits(usage: &Value) -> Vec<Value> {
    [("rolling", "5-hour", Some(HOURS_5)), ("weekly", "Weekly", Some(DAYS_7)), ("monthly", "Monthly", None)]
        .iter()
        .filter_map(|(key, label, duration)| {
            let w = &usage[*key];
            let mut l = json!({ "label": label, "percent": w["percent"].as_f64()? / 100.0, "resets_at": w["resetsAt"] });
            if let Some(d) = duration {
                l["duration_s"] = json!(d);
            }
            if let Some(s) = w["status"].as_str().filter(|s| !s.is_empty() && *s != "ok") {
                l["status"] = json!(s);
            }
            Some(l)
        })
        .collect()
}

// --- Copilot, Cursor, OpenRouter, DeepSeek -----------------------------------------------------

/// A GitHub token in gh's hosts.yml.
pub fn gh_token(hosts_yml: &str) -> Option<String> {
    hosts_yml.lines().find_map(|l| l.trim().strip_prefix("oauth_token:")?.split_whitespace().next().map(String::from))
}

/// Copilot's plan and quotas from `copilot_internal/user`. An unlimited quota isn't a limit, nor one the plan
/// doesn't include (Free's premium requests).
pub fn copilot_user(resp: &Value) -> Option<Value> {
    if resp["copilot_plan"].is_null() && resp["quota_snapshots"].is_null() {
        return None;
    }
    let resets = first(resp, &["quota_reset_date_utc", "quota_reset_date"]);
    let limits: Vec<Value> = [("premium_interactions", "Premium requests"), ("chat", "Chat"), ("completions", "Completions")]
        .iter()
        .filter_map(|(key, label)| {
            let q = &resp["quota_snapshots"][*key];
            let entitled = q["entitlement"].as_f64();
            if q["unlimited"] == true || q["has_quota"] == false || entitled == Some(0.0) {
                return None;
            }
            let left = q["percent_remaining"].as_f64()?;
            let detail = q["remaining"].as_f64().zip(entitled.filter(|e| *e > 0.0)).map(|(r, e)| format!("{} of {e}", r.round()));
            Some(json!({ "label": label, "percent": (1.0 - left / 100.0).clamp(0.0, 1.0), "resets_at": resets, "detail": detail }))
        })
        .collect();
    // The sku says Free ("free_limited_copilot") where the plan says "individual".
    let free = resp["access_type_sku"].as_str().is_some_and(|s| s.contains("free"));
    let plan = if free { Some("free") } else { resp["copilot_plan"].as_str() };
    Some(json!({ "plan": plan.map_or("Copilot".into(), |p| format!("Copilot {}", capital(p))), "limits": limits }))
}

pub fn cursor_token(auth: &Value) -> Option<String> {
    string(first(auth, &["accessToken", "token"]))
}

/// Cursor's plan and its fast requests this month.
pub fn cursor_usage(resp: &Value) -> Option<Value> {
    let plan = first(resp, &["membershipType", "plan"]).as_str().map(|m| match m.to_lowercase().as_str() {
        "pro" => "Cursor Pro".into(),
        "business" => "Cursor Business".into(),
        "hobby" => "Cursor Hobby".into(),
        _ => m.to_string(),
    });
    let fast = first(resp, &["fastRequests", "gpt4Usage"]);
    let limits: Vec<Value> = fast["numRequests"].as_f64().zip(fast["maxRequestUsage"].as_f64().filter(|m| *m > 0.0)).into_iter()
        .map(|(n, max)| json!({ "label": "Fast Requests", "percent": (n / max).clamp(0.0, 1.0), "resets_at": resp["startOfMonth"] }))
        .collect();
    (plan.is_some() || !limits.is_empty()).then(|| json!({ "plan": plan, "limits": limits }))
}

/// OpenRouter's key endpoint's answer (its credit limit and spend) and `/credits` (the balance). Never the key's
/// `label`: it's often the key itself, shortened.
pub fn openrouter_usage(resp: &Value, credits: &Value) -> Option<Value> {
    let data = resp["data"].as_object().map(|_| &resp["data"])?;
    let used = data["usage"].as_f64().unwrap_or(0.0);
    let mut limits = Vec::new();
    if let Some(cap) = data["limit"].as_f64().filter(|l| *l > 0.0) {
        limits.push(json!({ "label": "Credit Limit", "percent": (used / cap).clamp(0.0, 1.0), "detail": format!("${used:.2} of ${cap:.2}") }));
    } else if data["is_free_tier"] == true {
        limits.push(json!({ "label": "Free Tier", "percent": 0 }));
    }
    let c = &credits["data"];
    if let Some((total, spent)) = c["total_credits"].as_f64().zip(c["total_usage"].as_f64()) {
        limits.push(json!({ "label": "Balance", "percent": 0, "title": format!("${:.2}", total - spent) }));
    }
    Some(json!({ "plan": "OpenRouter", "limits": limits, "cost": data["usage_daily"], "week": data["usage_weekly"], "month": data["usage_monthly"] }))
}

/// DeepSeek's balances: a `title`, since a balance has no share used.
pub fn deepseek_usage(resp: &Value) -> Option<Value> {
    let limits: Vec<Value> = items(&resp["balance_infos"])
        .map(|b| {
            let currency = b["currency"].as_str().unwrap_or("USD");
            let (granted, paid) = (&b["granted_balance"], &b["topped_up_balance"]);
            let detail = (!granted.is_null() && !paid.is_null()).then(|| format!("{} granted · {} paid", text(granted), text(paid)));
            let total = if b["total_balance"].is_null() { "0".into() } else { text(&b["total_balance"]) };
            json!({ "label": format!("Balance ({currency})"), "percent": 0, "title": format!("{total} {currency}"), "detail": detail })
        })
        .collect();
    (!limits.is_empty()).then(|| json!({ "plan": "DeepSeek API", "limits": limits }))
}

// --- Amp, Pi -----------------------------------------------------------------------------------

/// `amp usage`'s Markdown: a `**<pool>:** $<left> remaining` line per balance (`$<left>/$<total>` for one that
/// refills, which makes it a limit), then its totals. Amp records no prompts: unknown, not zero.
pub fn amp_usage(out: &str) -> Option<Reading> {
    let dollars = |s: &str| s.trim().strip_prefix('$')?.replace(',', "").parse::<f64>().ok();
    let (mut limits, mut balances, mut tokens, mut cost) = (Vec::new(), Vec::new(), None, 0.0);
    for line in out.lines() {
        if let Some((pool, rest)) = line.strip_prefix("**").and_then(|l| l.split_once(":**"))
            && let Some((amount, _)) = rest.split_once(" remaining")
        {
            let amount = amount.trim();
            match amount.split_once('/').and_then(|(l, t)| dollars(l).zip(dollars(t).filter(|t| *t > 0.0))) {
                Some((left, total)) => limits.push(json!({ "label": pool, "percent": (1.0 - left / total).clamp(0.0, 1.0) })),
                None => balances.push(format!("{pool}: {amount} left")),
            }
        } else if let Some(n) = line.strip_prefix("Total tokens:") {
            tokens = n.trim().replace(',', "").parse().ok();
        } else if let Some(c) = line.strip_prefix("Total recorded cost:") {
            cost = dollars(c).unwrap_or(0.0);
        }
    }
    if limits.is_empty() && balances.is_empty() && tokens.is_none() {
        return None;
    }
    let plan = if balances.is_empty() { "Amp".into() } else { balances.join(" · ") };
    Some(Reading { plan: Some(plan), limits, tokens: Some(tokens.unwrap_or(0)), cost, ..Default::default() })
}

/// Pi's spend today and over seven days, from its session files.
pub fn pi_usage<'a>(lines: impl Iterator<Item = &'a str>, today: &str, week_start: i64) -> Option<Reading> {
    let (mut tokens, mut prompts, mut week_tokens, mut week_prompts) = (0, 0, 0, 0);
    for e in lines.filter_map(json_of).filter(|e| e["type"] == "message") {
        let stamp = e["timestamp"].as_str().unwrap_or("");
        if time::parse(stamp).is_none_or(|at| at < week_start) {
            continue;
        }
        let is_today = stamp.starts_with(today);
        let m = &e["message"];
        if m["role"] == "user" {
            week_prompts += 1;
            prompts += u64::from(is_today);
        } else if m["role"] == "assistant" {
            let u = &m["usage"];
            let total = match count(&u["totalTokens"]) {
                0 => ["input", "output", "cacheRead", "cacheWrite"].iter().map(|k| count(&u[*k])).sum(),
                n => n,
            };
            week_tokens += total;
            tokens += if is_today { total } else { 0 };
        }
    }
    (week_tokens > 0 || week_prompts > 0).then(|| Reading {
        plan: Some("Pi".into()),
        tokens: Some(tokens),
        prompts: Some(prompts),
        week_tokens: Some(week_tokens),
        week_prompts: Some(week_prompts),
        spend: true,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: &str = "2026-11-20";
    const NOW: &str = "2026-11-20T10:00:00.000Z";
    const NEVER: &str = "2999-01-01T00:00:00Z";

    fn text(lines: &[Value]) -> Vec<String> {
        lines.iter().map(Value::to_string).collect()
    }
    fn strs(lines: &[String]) -> impl Iterator<Item = &str> {
        lines.iter().map(String::as_str)
    }
    fn rows(limits: &[Value]) -> Vec<(&str, f64)> {
        limits.iter().map(|l| (l["label"].as_str().unwrap(), l["percent"].as_f64().unwrap())).collect()
    }
    fn stats(tokens: u64, prompts: u64, model: &str) -> Stats {
        Stats { tokens, prompts, model: Some(model.into()) }
    }

    #[test]
    fn names_belong_to_providers() {
        for (name, p) in [("claude-code", "claude"), ("Codex", "codex"), ("agy", "antigravity"), ("gemini", "antigravity"), ("github-copilot", "copilot"), ("cursor-agent", "cursor"), ("pi", "pi"), ("amp-x", "amp")] {
            assert_eq!(provider_of(name), Some(p));
        }
        assert_eq!(provider_of("ample"), None);
        assert!(PROVIDERS.iter().all(|p| provider_of(p.0) == Some(p.0)));
    }

    #[test]
    fn claude_counts_today_once_per_message() {
        let usage = json!({ "input_tokens": 10, "output_tokens": 5, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 9999 });
        let reply = json!({ "type": "assistant", "timestamp": NOW, "message": { "id": "a", "model": "claude-opus-5-5", "usage": usage } });
        let lines = text(&[
            json!({ "type": "user", "timestamp": NOW, "message": { "content": "hi" } }),
            json!({ "type": "user", "timestamp": NOW, "message": { "content": [{ "type": "tool_result" }] } }),
            json!({ "type": "user", "timestamp": NOW, "isMeta": true, "message": { "content": "meta" } }),
            reply.clone(),
            reply,
            json!({ "type": "assistant", "timestamp": "2000-01-01T00:00:00Z", "message": { "id": "b", "usage": usage } }),
        ]);
        assert_eq!(claude_stats(strs(&lines), TODAY), stats(115, 1, "claude-opus-5-5"));
    }

    #[test]
    fn claude_plan_and_limits() {
        assert_eq!(claude_login(&json!({ "claudeAiOauth": { "accessToken": "t", "rateLimitTier": "claude_max" } })), Some(("t".into(), Some("Max".into()))));
        assert_eq!(claude_login(&json!({})), None);
        assert_eq!(claude_limits(&json!({ "five_hour": { "utilization": 42, "resets_at": NEVER }, "seven_day": { "utilization": 7 } })), [
            json!({ "label": "Session (5-hour)", "percent": 0.42, "resets_at": NEVER, "duration_s": 18000 }),
            json!({ "label": "Weekly (7-day)", "percent": 0.07, "resets_at": null, "duration_s": 604800 }),
        ]);
        assert!(claude_limits(&json!({ "type": "error", "error": { "type": "rate_limit_error" } })).is_empty());
        let reply = |subtype| json!({ "type": "control_response", "response": { "subtype": subtype, "response": { "subscription_type": "claude_max", "rate_limits": { "limits": [
            { "kind": "session", "percent": 20, "resets_at": NEVER },
            { "kind": "weekly_all", "percent": 30 },
            { "kind": "weekly_scoped", "percent": 80, "scope": { "model": { "display_name": "Opus" } } },
        ] } } } });
        let cli = claude_cli(&reply("success")).unwrap();
        assert_eq!(cli["plan"], "Max");
        assert_eq!(rows(cli["limits"].as_array().unwrap()), [("Session (5-hour)", 0.2), ("Weekly (7-day)", 0.3), ("Weekly · Opus", 0.8)]);
        assert_eq!(claude_cli(&reply("error")), None);
    }

    #[test]
    fn claude_extra_usage_and_resets() {
        assert_eq!(claude_extra(&json!({ "extra_usage": { "is_enabled": false } })), None);
        assert_eq!(claude_extra(&json!({ "extra_usage": { "is_enabled": true, "monthly_limit": 5000, "used_credits": 1230, "utilization": 25, "currency": "USD", "decimal_places": 2 } })),
            Some(json!({ "label": "Extra usage", "percent": 0.25, "detail": "12.30 USD of 50.00 USD", "bar": false })));
        let resp = json!({ "cedar_ember": { "grants": [{ "resets_left": 1, "ends_at": "2026-10-22T16:00:00+00:00" }, { "resets_left": 0, "ends_at": NEVER }] } });
        let reset = claude_reset(&resp, time::parse("2026-09-30").unwrap());
        assert_eq!(reset_note(&reset).unwrap(), "1 limit reset available · expires 22 Oct");
        assert_eq!(claude_reset(&resp, time::parse("2026-11-01").unwrap()), Value::Null);
        assert_eq!(reset_note(&json!({ "count": 2 })).unwrap(), "2 limit resets available");
        assert_eq!(reset_note(&Value::Null), None);
    }

    #[test]
    fn codex_logs_give_todays_numbers_and_limits() {
        let count = |total| json!({ "timestamp": NOW, "type": "event_msg", "payload": { "type": "token_count", "info": { "total_token_usage": { "total_tokens": total } },
            "rate_limits": { "primary": { "used_percent": 42, "window_minutes": 300, "resets_at": 1_800_000_000 }, "secondary": { "used_percent": 7, "window_minutes": 10080 } } } }).to_string();
        let mut logs = CodexLogs::default();
        for (file, line) in [
            ("a", json!({ "timestamp": NOW, "type": "turn_context", "payload": { "model": "gpt-5" } }).to_string()),
            ("a", json!({ "timestamp": NOW, "type": "event_msg", "payload": { "type": "user_message" } }).to_string()),
            ("a", count(10)),
            ("a", count(30)),
            ("b", count(5)),
        ] {
            logs.line(file, &line, TODAY);
        }
        assert_eq!(logs.stats, stats(35, 1, "gpt-5"));
        assert_eq!(codex_limits(&logs.windows, 0), [
            json!({ "label": "5-hour window", "percent": 0.42, "resets_at": "2027-01-15T08:00:00Z", "duration_s": 18000 }),
            json!({ "label": "Weekly (7-day)", "percent": 0.07, "resets_at": null, "duration_s": 604800 }),
        ]);
    }

    #[test]
    fn codex_answers_from_its_app_server_and_endpoint() {
        let main = json!({ "limitId": "codex", "planType": "plus", "primary": { "usedPercent": 50, "windowDurationMins": 300, "resetsAt": 1_800_000_000 } });
        let rpc = codex_rpc(&json!({ "id": 2, "result": { "rateLimits": main, "rateLimitResetCredits": { "availableCount": 2 },
            "rateLimitsByLimitId": { "codex": main, "other": { "limitName": "Other", "primary": { "usedPercent": 20, "windowDurationMins": 10080 } } } } })).unwrap();
        assert_eq!((&rpc["plan"], &rpc["reset"]), (&json!("Plus"), &json!({ "count": 2 })));
        assert_eq!(rows(&codex_limits(&rpc["windows"], 0)), [("5-hour window", 0.5), ("Weekly · Other", 0.2)]);
        assert_eq!(codex_rpc(&json!({ "id": 2, "error": {} })), None);

        let live = codex_live(&json!({ "plan_type": "plus", "rate_limit": { "primary_window": { "used_percent": 50, "limit_window_seconds": 18000, "reset_at": 1_800_000_000 } },
            "additional_rate_limits": [{ "limit_name": "Mini", "rate_limit": { "primary_window": { "used_percent": 10, "limit_window_seconds": 604800 } } }] })).unwrap();
        let limits = codex_limits(&live["windows"], 0);
        assert_eq!(rows(&limits), [("5-hour window", 0.5), ("Weekly · Mini", 0.1)]);
        assert_eq!(limits[0]["resets_at"], "2027-01-15T08:00:00Z");
        assert_eq!(codex_live(&json!({ "detail": "Unauthorized" })), None);

        let snap = codex_snapshot(&json!({ "payload": { "rate_limits": { "limit_id": "codex", "plan_type": "pro", "primary": { "used_percent": 12, "window_minutes": 300 } } } })).unwrap();
        assert_eq!((snap["plan"].as_str(), rows(&codex_limits(&snap["windows"], 0))), (Some("Pro"), vec![("5-hour window", 0.12)]));
        assert_eq!(codex_credits(&json!({ "has_credits": true, "balance": "120" })).unwrap()["title"], "120 left");
        assert_eq!(codex_credits(&json!({ "has_credits": false })), None);
    }

    #[test]
    fn antigravity_counts_today_and_keeps_other_tiers_out_of_the_headline() {
        let brain = text(&[
            json!({ "type": "USER_INPUT", "created_at": NOW, "content": "hello\n<S>\nThe user changed setting `Model Selection` from None to Gemini 3.7 Flash (High).\n</S>" }),
            json!({ "type": "PLANNER_RESPONSE", "created_at": NOW, "input_tokens": 100, "cache_read_tokens": 50, "output_tokens": 25 }),
            json!({ "type": "PLANNER_RESPONSE", "created_at": "2000-01-01T00:00:00Z", "input_tokens": 999 }),
        ]);
        let chats = text(&[json!({ "type": "gemini", "timestamp": NOW, "model": "gemini-2.5-pro", "tokens": { "input": 200, "output": 100, "thoughts": 50 } })]);
        assert_eq!(antigravity_stats(strs(&brain), strs(&[]), TODAY), stats(175, 1, "Gemini 3.7 Flash (High)"));
        assert_eq!(antigravity_stats(strs(&[]), strs(&chats), TODAY), stats(350, 0, "gemini-2.5-pro"));
        assert_eq!(antigravity_probe(&json!({ "command": { "data": { "groups": [
            { "name": "Gemini Models", "buckets": [{ "window": "weekly", "remaining_fraction": 0.7 }, { "window": "5h", "remaining_fraction": 0.25, "reset_time": NEVER }] },
            { "name": "Claude Models", "buckets": [{ "name": "Session", "remaining_fraction": 0 }] },
        ] } } })), [
            json!({ "label": "Session (5-hour)", "percent": 0.75, "resets_at": NEVER, "duration_s": 18000, "primary": true }),
            json!({ "label": "Weekly (7-day)", "percent": 0.3, "resets_at": null, "duration_s": 604800, "primary": true }),
            json!({ "label": "Claude Models Session", "percent": 1.0, "resets_at": null, "primary": false }),
        ]);
    }

    #[test]
    fn grok_reads_turns_billing_and_login() {
        let usage = json!({ "inputTokens": 100, "outputTokens": 50, "modelUsage": { "grok-4.6": {} } });
        for at in [json!(NOW), json!(time::parse(NOW).unwrap() / 1000)] {
            let lines = text(&[json!({ "timestamp": at, "params": { "update": { "sessionUpdate": "turn_completed", "usage": usage } } })]);
            assert_eq!(grok_stats(strs(&lines), TODAY), stats(150, 1, "grok-4.6"));
        }
        assert_eq!(grok_login(&json!({ "a": { "auth_mode": "api_key", "key": "xai-1" } })), None);
        assert_eq!(grok_login(&json!({ "a": { "auth_mode": "oidc", "key": "k", "user_id": "u" } })), Some(("k".into(), "u".into())));
        assert_eq!(grok_billing(&json!({ "plan": "SuperGrok", "creditUsagePercent": 25 })).unwrap()["limits"][0]["percent"], 0.25);
        assert_eq!(grok_billing(&json!({ "error": "no" })), None);
        assert_eq!(grok_tier(&json!({ "payload": "{\"settings\":{\"subscription_tier_display\":\"SuperGrok Pro\"}}" })), Some("SuperGrok Pro".into()));
        assert_eq!(grok_cache(&json!({ "snapshot": { "plan": "SuperGrok", "percent": 80 } }))["limits"][0]["percent"], 0.8);
    }

    #[test]
    fn opencode_copilot_and_cursor() {
        let l = opencode_limits(&json!({ "rolling": { "percent": 35 }, "weekly": { "percent": 14, "status": "ok" }, "monthly": { "percent": 100, "resetsAt": "m", "status": "rate-limited" } }));
        assert_eq!(rows(&l), [("5-hour", 0.35), ("Weekly", 0.14), ("Monthly", 1.0)]);
        assert_eq!(l[2], json!({ "label": "Monthly", "percent": 1.0, "resets_at": "m", "status": "rate-limited" }));
        assert_eq!(opencode_key(&json!({ "opencode": { "key": "file" } })), Some("file".into()));

        assert_eq!(gh_token("github.com:\n    oauth_token: gho_x\n"), Some("gho_x".into()));
        assert_eq!(copilot_user(&json!({ "message": "Bad credentials" })), None);
        assert_eq!(copilot_user(&json!({ "copilot_plan": "individual", "access_type_sku": "free_limited_copilot", "quota_reset_date_utc": NEVER, "quota_snapshots": {
            "premium_interactions": { "entitlement": 0, "remaining": 0, "percent_remaining": 0, "has_quota": false },
            "chat": { "entitlement": 200, "remaining": 150, "percent_remaining": 75, "unlimited": false },
            "completions": { "unlimited": true, "percent_remaining": 100 },
        } })), Some(json!({ "plan": "Copilot Free", "limits": [{ "label": "Chat", "percent": 0.25, "resets_at": NEVER, "detail": "150 of 200" }] })));
        assert_eq!(generic_cache(&json!({ "sku": "Pro", "limits": [{ "label": "Session Token" }, { "label": "Premium" }] }), &["sku"]), json!({ "plan": "Pro", "limits": [{ "label": "Premium" }] }));

        assert_eq!(cursor_usage(&json!({ "membershipType": "pro", "fastRequests": { "numRequests": 45, "maxRequestUsage": 100 } })),
            Some(json!({ "plan": "Cursor Pro", "limits": [{ "label": "Fast Requests", "percent": 0.45, "resets_at": null }] })));
        assert_eq!(cursor_usage(&json!({ "error": "x" })), None);
    }

    #[test]
    fn balances_and_keys() {
        let or = openrouter_usage(&json!({ "data": { "label": "sk-or-v1-0e6...", "usage": 12, "limit": 100, "usage_daily": 1.5 } }), &json!({ "data": { "total_credits": 20, "total_usage": 7.25 } })).unwrap();
        assert_eq!(or["limits"], json!([{ "label": "Credit Limit", "percent": 0.12, "detail": "$12.00 of $100.00" }, { "label": "Balance", "percent": 0, "title": "$12.75" }]));
        assert_eq!(or["cost"], 1.5);
        assert!(!or.to_string().contains("sk-or"));
        assert_eq!(openrouter_usage(&json!({ "error": {} }), &Value::Null), None);
        assert_eq!(deepseek_usage(&json!({ "balance_infos": [{ "currency": "USD", "total_balance": "50.00", "granted_balance": "10.00", "topped_up_balance": "40.00" }] })).unwrap()["limits"][0],
            json!({ "label": "Balance (USD)", "percent": 0, "title": "50.00 USD", "detail": "10.00 granted · 40.00 paid" }));
        assert_eq!(key_from("sk-or-123\n"), Some("sk-or-123".into()));
        assert_eq!(key_from("{\"other\":1}"), None);
    }

    #[test]
    fn amp_and_pi() {
        let r = amp_usage("Signed in as a@b.c\n**Individual credits:** $1,208.62 remaining (set up auto-reload)\nTotal tokens: 2,192,014\nTotal recorded cost: $1.38\n").unwrap();
        assert_eq!(r.json(), Some(json!({ "tier_label": "Individual credits: $1,208.62 left", "limits": [], "today_tokens": 2_192_014, "today_cost": 1.38 })));
        assert_eq!(amp_usage("**Amp Free:** $7.50/$10 remaining (replenishes)\n").unwrap().limits, [json!({ "label": "Amp Free", "percent": 0.25 })]);
        assert!(amp_usage("Error: not signed in\n").is_none());

        let reply = |at, usage| json!({ "type": "message", "timestamp": at, "message": { "role": "assistant", "usage": usage } });
        let lines = text(&[
            json!({ "type": "message", "timestamp": NOW, "message": { "role": "user" } }),
            reply(NOW, json!({ "input": 10, "totalTokens": 18 })),
            reply("2026-11-17T09:00:00.000Z", json!({ "input": 100, "output": 20 })),
            reply("2026-11-01T09:00:00.000Z", json!({ "totalTokens": 999 })),
        ]);
        assert_eq!(pi_usage(strs(&lines), TODAY, time::parse("2026-11-14").unwrap()).unwrap().json(),
            Some(json!({ "tier_label": "Pi", "limits": [], "today_tokens": 18, "today_prompts": 1, "week_tokens": 138, "week_prompts": 1, "spend": true })));
    }
}
