//! A provider's last eight days of model calls, from its transcripts. Only numbers, model ids, project folders and
//! tool names are kept: never a prompt, a reply or a command.

use crate::files::{each_line, is_jsonl, recent};
use crate::parse::{antigravity_model, count, is_typed, json_of, when};
use crate::{sources, time};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

const AGE: Duration = Duration::from_secs(8 * 86_400);

/// One model call. `fresh` is the input not read from cache, of which `write` was written to it (`write1h` to
/// Anthropic's 1-hour cache); `cost` is in USD, where the agent records it.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Call {
    pub t: i64,
    pub model: String,
    pub fresh: u64,
    pub read: u64,
    pub out: u64,
    pub write: u64,
    pub write1h: u64,
    pub cost: f64,
    pub project: String,
    pub tools: Vec<String>,
    /// Sums every call of one prompt (Grok), so it has no context of its own.
    pub aggregate: bool,
}

#[derive(Default)]
pub struct Turns {
    pub sessions: Vec<Vec<Call>>,
    pub prompts: Vec<i64>,
    /// Weekly-limit readings (Codex logs them): when, percent, resets.
    pub readings: Vec<(i64, f64, i64)>,
}

impl Turns {
    fn session(&mut self, mut calls: Vec<Call>) {
        if !calls.is_empty() {
            calls.sort_by_key(|c| c.t);
            self.sessions.push(calls);
        }
    }
}

pub fn read(provider: &str, home: &Path) -> Turns {
    let mut turns = Turns::default();
    match provider {
        "claude" => claude(home, &mut turns),
        "codex" => codex(home, &mut turns),
        "grok" => grok(home, &mut turns),
        "antigravity" => antigravity(home, &mut turns),
        "opencode" => {
            let _ = opencode(home, &mut turns);
        }
        _ => {}
    }
    turns
}

fn stamp(v: &Value) -> Option<i64> {
    v.as_str().and_then(time::parse)
}
fn owned(v: &Value) -> String {
    v.as_str().unwrap_or("").into()
}

fn claude(home: &Path, turns: &mut Turns) {
    for path in recent(&home.join(".claude/projects"), AGE, &is_jsonl) {
        let (mut calls, mut by_id): (Vec<Call>, HashMap<String, usize>) = Default::default();
        each_line(&path, &["\"type\":\"assistant\"", "\"type\":\"user\""], |line| {
            let Some(e) = json_of(line) else { return };
            let Some(t) = stamp(&e["timestamp"]) else { return };
            let m = &e["message"];
            if e["type"] == "user" {
                if e["isMeta"] != true && e["isSidechain"] != true && is_typed(&m["content"]) {
                    turns.prompts.push(t);
                }
                return;
            }
            let u = &m["usage"];
            if e["type"] != "assistant" || !u.is_object() {
                return;
            }
            let write = count(&u["cache_creation_input_tokens"]);
            let call = Call {
                t,
                model: owned(&m["model"]),
                fresh: count(&u["input_tokens"]) + write,
                read: count(&u["cache_read_input_tokens"]),
                out: count(&u["output_tokens"]),
                write,
                write1h: count(&u["cache_creation"]["ephemeral_1h_input_tokens"]),
                project: owned(&e["cwd"]),
                tools: m["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "tool_use").map(|b| owned(&b["name"])).collect(),
                ..Default::default()
            };
            // A reply is written as one line per content block, all with its id: one call, the largest numbers.
            let id = owned(&m["id"]);
            if let Some(same) = by_id.get(&id).map(|i| &mut calls[*i]) {
                same.fresh = same.fresh.max(call.fresh);
                same.read = same.read.max(call.read);
                same.out = same.out.max(call.out);
                same.write = same.write.max(call.write);
                same.write1h = same.write1h.max(call.write1h);
                same.tools.extend(call.tools);
            } else {
                if !id.is_empty() {
                    by_id.insert(id, calls.len());
                }
                calls.push(call);
            }
        });
        turns.session(calls);
    }
}

fn codex(home: &Path, turns: &mut Turns) {
    let needles = ["\"session_meta\"", "\"turn_context\"", "\"user_message\"", "\"task_started\"", "\"function_call\"", "\"custom_tool_call\"", "\"token_count\""];
    for path in recent(&home.join(".codex/sessions"), AGE, &is_jsonl) {
        let (mut calls, mut tools) = (Vec::new(), Vec::new());
        let (mut project, mut model, mut total) = (String::new(), String::new(), None);
        each_line(&path, &needles, |line| {
            let Some(e) = json_of(line) else { return };
            let p = &e["payload"];
            if e["type"] == "session_meta" || e["type"] == "turn_context" {
                for (kept, key) in [(&mut project, "cwd"), (&mut model, "model")] {
                    if let Some(s) = p[key].as_str().filter(|s| !s.is_empty()) {
                        *kept = s.into();
                    }
                }
                return;
            }
            match p["type"].as_str() {
                Some("function_call" | "custom_tool_call") => tools.push(owned(&p["name"])),
                Some("user_message" | "task_started") => turns.prompts.extend(stamp(&e["timestamp"])),
                Some("token_count") => {
                    let Some(t) = stamp(&e["timestamp"]) else { return };
                    for w in [&p["rate_limits"]["primary"], &p["rate_limits"]["secondary"]] {
                        if let (Some(10_080), Some(pct), Some(resets)) = (w["window_minutes"].as_i64(), w["used_percent"].as_f64(), w["resets_at"].as_i64()) {
                            turns.readings.push((t, pct, resets * 1000));
                        }
                    }
                    // A repeat with the same running total is a limits update, not a call.
                    let (last, sum) = (&p["info"]["last_token_usage"], p["info"]["total_token_usage"]["total_tokens"].as_u64());
                    if !last.is_object() || (total.is_some() && total == sum) {
                        return;
                    }
                    total = sum;
                    let read = count(&last["cached_input_tokens"]);
                    calls.push(Call {
                        t,
                        model: model.clone(),
                        fresh: count(&last["input_tokens"]).saturating_sub(read),
                        read,
                        out: count(&last["output_tokens"]),
                        write: count(&last["cache_write_input_tokens"]),
                        project: project.clone(),
                        tools: std::mem::take(&mut tools),
                        ..Default::default()
                    });
                }
                _ => {}
            }
        });
        turns.session(calls);
    }
}

fn grok(home: &Path, turns: &mut Turns) {
    for path in recent(&home.join(".grok/sessions"), AGE, &|p| p.ends_with("updates.jsonl")) {
        // sessions/<folder, its slashes as %2F>/<session>/updates.jsonl
        let project = path.ancestors().nth(2).and_then(Path::file_name).map(|n| n.to_string_lossy().replace("%2F", "/")).unwrap_or_default();
        let (mut calls, mut tools) = (Vec::new(), Vec::new());
        each_line(&path, &["\"tool_call\"", "\"turn_completed\""], |line| {
            let Some(e) = json_of(line) else { return };
            let up = &e["params"]["update"];
            if up["sessionUpdate"] == "tool_call" {
                tools.push(owned(&up["title"]).split(' ').next().unwrap_or("").to_string());
            } else if up["sessionUpdate"] == "turn_completed" && up["usage"].is_object() {
                let Some(t) = when(&e["timestamp"]) else { return };
                let u = &up["usage"];
                let read = count(&u["cachedReadTokens"]);
                turns.prompts.push(t);
                calls.push(Call {
                    t,
                    model: u["modelUsage"].as_object().and_then(|m| m.keys().next().cloned()).unwrap_or_default(),
                    fresh: count(&u["inputTokens"]).saturating_sub(read),
                    read,
                    out: count(&u["outputTokens"]),
                    write: count(&u["cacheCreationTokens"]),
                    write1h: 0,
                    // In ticks of 10^-10 USD.
                    cost: u["costUsdTicks"].as_f64().unwrap_or(0.0) / 1e10,
                    project: project.clone(),
                    tools: std::mem::take(&mut tools),
                    aggregate: true,
                });
            }
        });
        turns.session(calls);
    }
}

fn antigravity(home: &Path, turns: &mut Turns) {
    let base = home.join(".gemini/antigravity-cli");
    // Its project is in its prompt history, by conversation.
    let mut projects = HashMap::new();
    each_line(&base.join("history.jsonl"), &["\"conversationId\""], |line| {
        if let Some(e) = json_of(line) {
            projects.insert(owned(&e["conversationId"]), owned(&e["workspace"]));
        }
    });
    for path in recent(&base.join("brain"), AGE, &|p| p.ends_with("logs/transcript.jsonl")) {
        // brain/<conversation>/.system_generated/logs/transcript.jsonl
        let conversation = path.ancestors().nth(3).and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let project = projects.get(&conversation).cloned().unwrap_or_default();
        let (mut calls, mut model) = (Vec::new(), String::new());
        each_line(&path, &["\"USER_INPUT\"", "\"input_tokens\""], |line| {
            let Some(e) = json_of(line) else { return };
            let Some(t) = stamp(&e["created_at"]) else { return };
            if e["type"] == "USER_INPUT" {
                // Older steps name no model: a prompt says when the person picked one.
                if let Some(m) = e["content"].as_str().and_then(antigravity_model) {
                    model = m;
                }
                turns.prompts.push(t);
            } else if e["input_tokens"].is_number() {
                calls.push(Call {
                    t,
                    model: e["model"].as_str().filter(|m| !m.is_empty()).unwrap_or(&model).into(),
                    fresh: count(&e["input_tokens"]),
                    read: count(&e["cache_read_tokens"]),
                    out: count(&e["output_tokens"]),
                    project: project.clone(),
                    tools: e["tool_calls"].as_array().into_iter().flatten().map(|c| owned(&c["name"])).collect(),
                    ..Default::default()
                });
            }
        });
        turns.session(calls);
    }
}

/// OpenCode v2's messages (v1 keeps only older sessions).
fn opencode(home: &Path, turns: &mut Turns) -> rusqlite::Result<()> {
    let db = sources::opencode_db(home)?;
    let since = time::now() - 8 * time::DAY;
    let mut stmt = db.prepare(
        "select m.session_id, m.time_created, m.data, coalesce(s.directory, '')
         from session_message m left join session_v2 s on s.id = m.session_id
         where m.type = 'assistant' and m.time_created >= ?1 order by m.session_id",
    )?;
    let mut sessions: HashMap<String, Vec<Call>> = HashMap::new();
    let mut rows = stmt.query([since])?;
    while let Some(r) = rows.next()? {
        let Some(m) = json_of(&r.get::<_, String>(2)?) else { continue };
        let k = &m["tokens"];
        let write = count(&k["cache"]["write"]);
        sessions.entry(r.get(0)?).or_default().push(Call {
            t: r.get(1)?,
            model: owned(&m["model"]["id"]),
            fresh: count(&k["input"]) + write,
            read: count(&k["cache"]["read"]),
            out: count(&k["output"]) + count(&k["reasoning"]),
            write,
            cost: m["cost"].as_f64().unwrap_or(0.0),
            project: r.get(3)?,
            tools: m["content"].as_array().into_iter().flatten().filter(|c| c["type"] == "tool").map(|c| owned(&c["name"])).collect(),
            ..Default::default()
        });
    }
    for calls in sessions.into_values() {
        turns.session(calls);
    }
    let mut stmt = db.prepare("select time_created from session_message where type = 'user' and time_created >= ?1")?;
    for t in stmt.query_map([since], |r| r.get(0))? {
        turns.prompts.push(t?);
    }
    Ok(())
}
