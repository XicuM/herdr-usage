//! The last seven days of one provider, in USD at API prices: what each day cost, where the money went, and the
//! costliest sessions.

use crate::parse::duration_of;
use crate::time::{self, DAY};
use crate::turns::{Call, Turns};
use serde_json::{Value, json};
use std::collections::HashMap;

/// The providers whose transcripts record every model call's tokens.
pub const PROVIDERS: [&str; 5] = ["claude", "codex", "grok", "opencode", "antigravity"];
/// A call whose context is over this many tokens is a long one.
const LONG_CONTEXT: u64 = 200_000;
/// Two readings whose resets are this close are of the same window.
const SAME_WINDOW: i64 = 3_600_000;

/// A weekly-limit reading: when, percent used (0–100), and when the window resets.
pub type Reading = (i64, f64, i64);

/// USD per 1M tokens: input, cache read, output.
type Rates = [f64; 3];
/// A model, its rates, and those for a whole call over so many input tokens.
type Price = (&'static str, Rates, Option<(u64, Rates)>);

/// API prices, from Anthropic's model table, OpenAI's and Google's pricing pages (read 2026-12-04; Opus 5.6 and
/// Sonnet 5.6, 2026-12-10). Haiku 5.5's and Sonnet 4.6's cache reads aren't printed: 0.1× input,
/// Anthropic's usual. A model not listed (codex-auto-review, retired Gemini Flash models) is unpriced, never $0.
const PRICES: [Price; 14] = [
    ("claude-fable-5-2", [8.0, 0.2, 40.0], None),
    ("claude-opus-5-6", [4.0, 0.2, 20.0], None),
    ("claude-sonnet-5-6", [2.0, 0.1, 10.0], None),
    ("claude-opus-5-5", [4.0, 0.2, 20.0], None),
    ("claude-sonnet-5-5", [2.0, 0.1, 10.0], None),
    ("claude-haiku-5-5", [0.1, 0.01, 0.5], Some((100_000, [0.5, 0.05, 2.5]))),
    ("claude-sonnet-4-6", [3.0, 0.3, 15.0], None),
    ("gpt-6.1-sol", [2.0, 0.1, 10.0], Some((272_000, [4.0, 0.2, 15.0]))),
    ("gpt-6-luna", [0.1, 0.01, 0.5], Some((272_000, [0.2, 0.02, 0.75]))),
    ("gpt-6.1-terra", [1.0, 0.05, 5.0], Some((272_000, [2.0, 0.1, 7.5]))),
    ("gpt-6-astra", [10.0, 1.0, 50.0], Some((272_000, [20.0, 2.0, 75.0]))),
    ("gemini-4-hydrogen", [1.5, 0.075, 7.5], None),
    ("gemini-4-neon", [3.0, 0.15, 15.0], None),
    ("gemini-4-carbon", [4.0, 0.2, 20.0], None),
];

/// A model's price row: its id ("claude-opus-5-5"), or Antigravity's id or name for it with an effort
/// ("gemini-4-hydrogen-medium", "Gemini 4 Hydrogen (Medium)"), which doesn't change the price.
fn price_of(model: &str) -> Option<&'static Price> {
    let (mut key, mut depth) = (String::new(), 0);
    for c in model.to_lowercase().chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ if depth <= 0 => key.push(c),
            _ => {}
        }
    }
    let key = key.split_whitespace().collect::<Vec<_>>().join("-");
    let find = |k: &str| PRICES.iter().find(|p| p.0 == k);
    find(&key).or_else(|| find(&key.replace('.', "-"))).or_else(|| {
        let base = ["-low", "-medium", "-high"].iter().find_map(|effort| key.strip_suffix(effort))?;
        find(base)
    })
}

/// What one call cost.
#[derive(Default)]
struct Cost {
    usd: f64,
    /// Fresh input, cache writes, cache reads, output; none when the agent recorded only the sum.
    parts: Option<[f64; 4]>,
    /// The price of one fresh and one cached token.
    fresh: f64,
    read: f64,
}

/// Anthropic charges a cache write 1.25× input (5-minute cache) or 2× (1-hour); OpenAI and Google don't charge
/// writes. None when the model has no price.
fn cost_of(c: &Call) -> Option<Cost> {
    if c.cost > 0.0 {
        return Some(Cost { usd: c.cost, ..Default::default() });
    }
    let (_, rates, long) = price_of(&c.model)?;
    let [i, r, o] = long.filter(|(over, _)| c.fresh + c.read > *over).map_or(*rates, |(_, l)| l).map(|x| x / 1e6);
    let write = if c.model.to_lowercase().contains("claude") {
        c.write.saturating_sub(c.write1h) as f64 * 1.25 + c.write1h as f64 * 2.0
    } else {
        c.write as f64
    };
    let parts = [c.fresh.saturating_sub(c.write) as f64 * i, write * i, c.read as f64 * r, c.out as f64 * o];
    let fresh = if c.fresh > 0 { (parts[0] + parts[1]) / c.fresh as f64 } else { i };
    Some(Cost { usd: parts.iter().sum(), parts: Some(parts), fresh, read: r })
}

/// A provider's weekly limit as a reading: the account-wide window, not a per-model one ("Weekly · Opus").
pub fn weekly_reading(limits: &[Value], now: i64) -> Option<Reading> {
    limits.iter().find_map(|l| {
        let resets = time::parse(l["resets_at"].as_str()?)?;
        let headline = l["primary"] != false && l["bar"] != false && !l["label"].as_str()?.contains('·');
        (headline && duration_of(l) == Some(7 * 86_400) && resets >= now).then_some((now, (l["percent"].as_f64()? * 1000.0).round() / 10.0, resets))
    })
}

/// Adds a reading when it says something new, keeping eight days.
pub fn add_reading(list: &mut Vec<Reading>, r: Reading) {
    if list.last().is_some_and(|l| l.1 == r.1 && (l.2 - r.2).abs() < SAME_WINDOW) {
        return;
    }
    list.retain(|x| x.0 >= r.0 - 8 * DAY);
    list.push(r);
}

/// Share of the weekly limit used on each day: each rise over the highest reading so far in its window counts on
/// the day it was seen. A later window's first reading counts in full (its reset was seen); a reading of an older
/// window after it (a sub-agent's copy of old history) and the very first one (a baseline) count nothing. A day
/// with no reading is null.
fn daily_share(mut readings: Vec<Reading>, days: &[String]) -> Vec<Option<f64>> {
    readings.sort_by_key(|r| r.0);
    let mut share = vec![None; days.len()];
    let mut window: Option<(i64, f64)> = None;
    for (at, pct, resets) in readings {
        let rise = match &mut window {
            None => {
                window = Some((resets, pct));
                0.0
            }
            Some((reset, high)) if (resets - *reset).abs() < SAME_WINDOW => {
                let rise = (pct - *high).max(0.0);
                *high = high.max(pct);
                rise
            }
            Some((reset, _)) if resets > *reset => {
                window = Some((resets, pct));
                pct
            }
            Some(_) => continue,
        };
        if let Some(i) = days.iter().position(|d| *d == time::date(at)) {
            *share[i].get_or_insert(0.0) += rise;
        }
    }
    share
}

#[derive(Default, Clone)]
struct Day {
    tokens: u64,
    usd: f64,
    prompts: u64,
}

#[derive(Default)]
struct Session<'a> {
    project: &'a str,
    day: usize,
    turns: u64,
    tokens: u64,
    usd: Option<f64>,
    input: u64,
    compactions: u64,
}

/// What the popup shows. Three costs to act on:
/// - Long contexts: calls with over `LONG_CONTEXT` tokens of context.
/// - Tool output: what it cost as it came in (the call after the tool ran, at that call's fresh price), plus every
///   later call that read it again from cache until the session ended or compacted (its context fell by half).
/// - Cache misses: a call that sent more than half of the previous call's context again, uncached; what that cost
///   over reading it from cache. Idle when it came after the cache's lifetime, else rewritten.
///
/// Calls with no price count as unpriced. Aggregated calls have no context of their own: no misses or tool output.
pub fn of(turns: &Turns, history: &[Reading], now: i64) -> Value {
    let start = time::week_start(now);
    let names: Vec<String> = (0..7).map(|i| time::date(start + i * DAY)).collect();
    let day_of = |t: i64| usize::try_from((t - start).div_euclid(DAY)).ok().filter(|d| *d < 7);
    let mut days = vec![Day::default(); 7];
    for d in turns.prompts.iter().filter_map(|t| day_of(*t)) {
        days[d].prompts += 1;
    }
    let (mut usd, mut recorded, mut parts, mut aggregate) = (0.0, 0.0, [0.0; 4], false);
    let (mut unpriced_calls, mut unpriced_tokens, mut long_usd, mut long_calls) = (0u64, 0u64, 0.0, 0u64);
    let (mut miss_usd, mut idle, mut rewritten) = (0.0, 0u64, 0u64);
    let mut tools: HashMap<&str, f64> = HashMap::new();
    let mut sessions = Vec::new();
    for calls in &turns.sessions {
        let mut s = Session::default();
        // Tokens of each tool's output still in the context.
        let mut carried: HashMap<&str, f64> = HashMap::new();
        for (i, c) in calls.iter().enumerate() {
            let context = c.fresh + c.read;
            let prev = i.checked_sub(1).map(|i| &calls[i]);
            let before = prev.map_or(0, |p| p.fresh + p.read);
            let day = day_of(c.t);
            let cost = cost_of(c);
            if !c.aggregate && before > 20_000 && context < before / 2 {
                carried.clear();
                s.compactions += u64::from(day.is_some());
            }
            if let Some(d) = day {
                days[d].tokens += c.fresh + c.out;
                aggregate |= c.aggregate;
                if let Some(cost) = &cost {
                    usd += cost.usd;
                    days[d].usd += cost.usd;
                    *s.usd.get_or_insert(0.0) += cost.usd;
                    match cost.parts {
                        Some(p) => parts.iter_mut().zip(p).for_each(|(sum, x)| *sum += x),
                        None => recorded += cost.usd,
                    }
                    if context > LONG_CONTEXT {
                        long_usd += cost.usd;
                        long_calls += 1;
                    }
                    for (tool, size) in &carried {
                        *tools.entry(tool).or_default() += size * cost.read;
                    }
                } else {
                    unpriced_calls += 1;
                    unpriced_tokens += context + c.out;
                }
                // The folder the session started in: Claude's follows each `cd`, and the start is the shortest.
                if !c.project.is_empty() && (s.project.is_empty() || c.project.len() < s.project.len()) {
                    s.project = &c.project;
                }
                s.day = d;
                s.turns += 1;
                s.tokens += c.fresh + c.out;
                s.input += context;
            }
            let Some(prev) = prev.filter(|_| !c.aggregate) else { continue };
            let priced = cost.filter(|x| day.is_some() && x.parts.is_some());
            let resent = c.fresh.saturating_sub(context.saturating_sub(before));
            if day.is_some() && resent > before / 2 && before > 2_000 {
                if let Some(cost) = &priced {
                    miss_usd += resent as f64 * (cost.fresh - cost.read);
                }
                // A prompt cache lives an hour when the call before wrote to that one, else 5 minutes.
                if c.t - prev.t > if prev.write1h > 0 { 3_600_000 } else { 300_000 } {
                    idle += 1;
                } else {
                    rewritten += 1;
                }
            }
            let grown = context.saturating_sub(before + prev.out);
            if grown > 0 {
                let size = grown as f64 / prev.tools.len().max(1) as f64;
                for tool in &prev.tools {
                    *tools.entry(tool).or_default() += priced.as_ref().map_or(0.0, |x| size * x.fresh);
                    *carried.entry(tool).or_default() += size;
                }
            }
        }
        if s.turns > 0 {
            sessions.push(s);
        }
    }
    let shares = daily_share(history.iter().chain(&turns.readings).copied().collect(), &names);
    let mut top: Vec<(&str, f64)> = tools.into_iter().filter(|t| t.1 > 0.0).collect();
    top.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
    sessions.sort_by(|a, b| b.usd.unwrap_or(0.0).total_cmp(&a.usd.unwrap_or(0.0)).then(b.tokens.cmp(&a.tokens)));
    json!({
        "days": days.iter().zip(&names).zip(shares).map(|((d, name), pct)| json!({ "d": name, "tokens": d.tokens, "usd": d.usd, "prompts": d.prompts, "pct": pct })).collect::<Vec<_>>(),
        "usd": usd,
        "parts": { "input": parts[0], "write": parts[1], "read": parts[2], "out": parts[3], "recorded": recorded },
        "unpriced": { "calls": unpriced_calls, "tokens": unpriced_tokens },
        "agg": aggregate,
        "long": { "usd": long_usd, "calls": long_calls },
        "miss": { "usd": miss_usd, "idle": idle, "rewritten": rewritten },
        "tool": { "usd": top.iter().map(|t| t.1).fold(0.0, |a, b| a + b), "top": top.iter().take(3).map(|(name, usd)| json!({ "name": name, "usd": usd })).collect::<Vec<_>>() },
        "sessions": sessions.iter().take(3).map(|s| json!({
            "project": s.project.rsplit('/').find(|p| !p.is_empty()).unwrap_or(""), "day": names[s.day], "turns": s.turns, "tokens": s.tokens,
            "usd": s.usd, "context": (s.input as f64 / s.turns as f64).round() as u64, "compactions": s.compactions,
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: f64 = 1e-6;
    fn at(h: i64, m: i64) -> i64 {
        time::parse("2026-11-20").unwrap() + (h * 60 + m) * 60_000
    }
    fn call(t: i64, fresh: u64, read: u64, out: u64, tools: &[&str]) -> Call {
        Call { t, model: "claude-opus-5-5".into(), fresh, read, out, project: "/p/app".into(), tools: tools.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }
    fn insights(calls: Vec<Call>) -> Value {
        of(&Turns { sessions: vec![calls], prompts: vec![at(9, 0)], readings: vec![] }, &[], at(10, 0))
    }
    fn near(v: &Value, want: f64) {
        assert!((v.as_f64().unwrap() - want).abs() < 1e-9, "{v} ≠ {want}");
    }

    #[test]
    fn prices_misses_and_the_tool_output_read_again() {
        let r = insights(vec![
            call(at(9, 0), 30_000, 0, 200, &["Bash"]),
            call(at(9, 1), 10_000, 30_000, 100, &[]), // the tool's output: 10k more context
            call(at(9, 2), 100, 40_000, 100, &[]),    // reads it again
            call(at(9, 30), 40_000, 0, 100, &[]),     // 28 min later: the whole context again, uncached
        ]);
        let usd = 80_100.0 * 4.0 * M + 70_000.0 * 0.2 * M + 500.0 * 20.0 * M;
        near(&r["usd"], usd);
        near(&r["parts"]["read"], 70_000.0 * 0.2 * M);
        near(&r["days"][6]["usd"], usd);
        assert_eq!((&r["days"][6]["prompts"], &r["days"][6]["tokens"]), (&json!(1), &json!(80_600)));
        assert_eq!(r["miss"]["idle"], 1);
        near(&r["miss"]["usd"], 40_000.0 * 3.8 * M);
        // 10k growth less the 200 the reply wrote, then read by the next two calls.
        assert_eq!(r["tool"]["top"][0]["name"], "Bash");
        near(&r["tool"]["usd"], 9_800.0 * 4.0 * M + 2.0 * 9_800.0 * 0.2 * M);
        let s = &r["sessions"][0];
        assert_eq!((&s["project"], &s["turns"], &s["context"], &s["compactions"]), (&json!("app"), &json!(4), &json!(37_525), &json!(0)));
    }

    #[test]
    fn a_compaction_drops_the_tool_output_it_carried() {
        let r = insights(vec![
            call(at(9, 0), 30_000, 0, 0, &["Read"]),
            call(at(9, 1), 20_000, 30_000, 0, &[]),
            call(at(9, 2), 100, 50_000, 0, &[]),
            call(at(9, 3), 5_000, 0, 0, &[]),
            call(at(9, 4), 100, 5_000, 0, &[]),
        ]);
        assert_eq!(r["sessions"][0]["compactions"], 1);
        near(&r["tool"]["usd"], 20_000.0 * 4.0 * M + 20_000.0 * 0.2 * M);
    }

    #[test]
    fn aggregates_keep_their_recorded_cost_and_unpriced_calls_are_counted() {
        let grok = |t, cost| Call { cost, aggregate: true, model: "grok-x".into(), ..call(t, 50_000, 0, 10, &["read_file"]) };
        let r = insights(vec![grok(at(9, 0), 0.25), grok(at(9, 30), 0.5)]);
        assert_eq!(r["agg"], true);
        near(&r["parts"]["recorded"], 0.75);
        assert_eq!((&r["miss"]["idle"], &r["tool"]["usd"]), (&json!(0), &json!(0.0)));
        let r = insights(vec![Call { model: "codex-auto-review".into(), ..call(at(9, 0), 1_000, 500, 10, &[]) }]);
        assert_eq!((&r["unpriced"], &r["sessions"][0]["usd"]), (&json!({ "calls": 1, "tokens": 1_510 }), &Value::Null));
    }

    #[test]
    fn prices_by_name_cache_write_and_long_context() {
        for (name, id) in [("Gemini 4 Hydrogen (Medium)", "gemini-4-hydrogen"), ("gemini-4-neon-high", "gemini-4-neon"), ("Claude Sonnet 5.5 (Thinking)", "claude-sonnet-5-5"), ("gpt-6.1-sol", "gpt-6.1-sol")] {
            assert_eq!(price_of(name).map(|p| p.0), Some(id));
        }
        assert!(price_of("codex-auto-review").is_none());
        let c = cost_of(&Call { write: 3_000, write1h: 1_000, ..call(0, 3_000, 0, 0, &[]) }).unwrap();
        assert!((c.usd - (2_000.0 * 1.25 + 1_000.0 * 2.0) * 4.0 * M).abs() < 1e-12);
        let long = cost_of(&Call { model: "gpt-6.1-sol".into(), ..call(0, 100_000, 200_000, 1_000, &[]) }).unwrap();
        assert!((long.usd - (100_000.0 * 4.0 + 200_000.0 * 0.2 + 1_000.0 * 15.0) * M).abs() < 1e-12);
    }

    #[test]
    fn daily_share_counts_rises_and_a_seen_reset_in_full() {
        let day = |n: i64, h: i64| time::parse("2026-11-01").unwrap() + ((n - 1) * 24 + h) * 3_600_000;
        let days = ["2026-11-02", "2026-11-03", "2026-11-04", "2026-11-05"].map(String::from);
        let (w1, w2) = (day(5, 9), day(12, 9));
        let readings = vec![
            (day(2, 12), 40.0, w1),
            (day(2, 14), 45.0, w1 + 30),
            (day(3, 12), 43.0, w1), // a sub-agent's older copy: no rise
            (day(3, 13), 60.0, w1),
            (day(5, 10), 8.0, w2), // after the reset: all of it
            (day(5, 11), 30.0, w1), // the old window again: ignored
        ];
        assert_eq!(daily_share(readings, &days), [Some(5.0), Some(15.0), None, Some(8.0)]);
    }

    #[test]
    fn a_weekly_reading_is_kept_when_it_says_something_new() {
        let end = "2099-01-01T00:00:00Z";
        let limit = |label, percent, s| json!({ "label": label, "percent": percent, "resets_at": end, "duration_s": s });
        let limits = [limit("Session (5-hour)", 0.2, 18_000), limit("Weekly · Opus", 0.9, 604_800), limit("Weekly (7-day)", 0.413, 604_800)];
        let r = weekly_reading(&limits, 1000).unwrap();
        assert_eq!(r, (1000, 41.3, time::parse(end).unwrap()));
        let mut list = vec![];
        add_reading(&mut list, r);
        add_reading(&mut list, (2000, 41.3, r.2));
        assert_eq!(list, [r]);
        add_reading(&mut list, (3000, 42.0, r.2));
        assert_eq!(list.len(), 2);
    }
}
