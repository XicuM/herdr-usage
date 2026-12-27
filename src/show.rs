//! Entries as text, for a terminal.

use crate::{parse, time};
use serde_json::{Map, Value};

pub fn text(entries: &Map<String, Value>, now: i64) -> String {
    let blocks: Vec<String> = entries.iter().map(|(p, e)| block(p, e, now)).collect();
    if blocks.is_empty() { "No AI accounts found on this machine.\n".into() } else { blocks.join("\n") }
}

fn block(provider: &str, entry: &Value, now: i64) -> String {
    let name = parse::PROVIDERS.iter().find(|p| p.0 == provider).map_or(provider, |p| p.1);
    let u = &entry["usage"];
    let mut out = name.to_string();
    if let Some(t) = u["tier_label"].as_str() {
        out += &format!(" · {t}");
    }
    if let Some(at) = entry["limitsAt"].as_i64().or(entry["at"].as_i64()) {
        out += &format!("  ({}{} ago)", if entry["failed"] == true { "last good reading " } else { "" }, span(now - at));
    }
    out.push('\n');
    if u.is_null() {
        let why = entry["error"].as_str().unwrap_or(if entry.is_null() { "not read yet" } else { "nothing recorded, or signed out" });
        return format!("{out}  {why}\n");
    }
    for l in u["limits"].as_array().into_iter().flatten() {
        let resets = l["resets_at"].as_str().and_then(time::parse);
        let passed = resets.is_some_and(|r| r < now);
        let left = match l["title"].as_str() {
            _ if passed => "—".into(),
            Some(t) => t.into(),
            None => format!("{:.0}% left", (1.0 - l["percent"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0)) * 100.0),
        };
        let notes: Vec<String> = [
            l["status"].as_str().map(String::from),
            l["detail"].as_str().map(String::from),
            resets.map(|r| if passed { "has reset, waiting for a new reading".into() } else { format!("resets in {}", span(r - now)) }),
        ].into_iter().flatten().collect();
        out += format!("  {:<26} {left:<11} {}", l["label"].as_str().unwrap_or("Limit"), notes.join(" · ")).trim_end();
        out.push('\n');
    }
    if let Some(note) = u["reset_note"].as_str() {
        out += &format!("  {note}\n");
    }
    for (when, key) in [("Today", "today"), ("7 days", "week"), ("Month", "month")] {
        let n = |what: &str| &u[format!("{key}_{what}")];
        let said: Vec<String> = [
            n("tokens").as_u64().map(|n| format!("{} tokens", short(n))),
            n("prompts").as_u64().map(|n| format!("{n} prompts")),
            n("cost").as_f64().map(|n| format!("${n:.2}")),
        ].into_iter().flatten().collect();
        if !said.is_empty() {
            out += &format!("  {when}: {}\n", said.join(" · "));
        }
    }
    out
}

/// "2d 10h", "2h 13m", "4m", "20s".
fn span(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m", s / 60),
        3600..86_400 => format!("{}h {}m", s / 3600, s / 60 % 60),
        _ => format!("{}d {}h", s / 86_400, s / 3600 % 24),
    }
}

fn short(n: u64) -> String {
    [(1e9, "B"), (1e6, "M"), (1e3, "k")].iter().find(|(div, _)| n as f64 >= *div).map_or(n.to_string(), |(div, unit)| format!("{:.1}{unit}", n as f64 / div))
}
