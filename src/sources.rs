//! Where each provider's numbers are on this machine: its CLI, its usage endpoint with the sign-in already here, its
//! transcripts, and as a last resort another tool's usage file. Tokens only go in a request's header: they are never
//! printed, logged or stored.

use crate::files::{is_jsonl, lines, recent};
use crate::parse::{self, Reading, json_of};
use crate::store::Live;
use crate::{run, time};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Transcripts last written before this hold nothing from today.
const RECENT: Duration = Duration::from_secs(26 * 3600);
const CLI_TIMEOUT: Duration = Duration::from_secs(15);

/// Whether this machine has something of `provider`'s to read.
pub fn present(provider: &str, home: &Path) -> bool {
    let any = |paths: &[&str]| paths.iter().any(|p| home.join(p).exists());
    let var = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    match provider {
        "claude" => any(&[".claude/projects", ".claude/.credentials.json"]),
        "codex" => any(&[".codex/auth.json", ".codex/sessions"]),
        "antigravity" => any(&[".gemini/antigravity-cli", ".gemini/tmp"]),
        "grok" => any(&[".grok/auth.json", ".grok/sessions"]),
        "opencode" => any(&[OPENCODE_DB, ".local/share/opencode/auth.json"]),
        "copilot" => any(&[".config/github-copilot/hosts.json"]),
        "cursor" => any(&[".cursor/auth.json", ".cursor/credentials.json"]),
        "openrouter" => any(&[".config/openrouter/key.txt", ".openrouter/auth.json"]) || var("OPENROUTER_API_KEY"),
        "deepseek" => any(&[".config/deepseek/key.txt", ".deepseek/auth.json"]) || var("DEEPSEEK_API_KEY"),
        "pi" => any(&[".pi/agent/sessions"]),
        "amp" => std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("amp").is_file())),
        _ => false,
    }
}

pub fn read(provider: &str, home: &Path, live: &mut Live) -> Option<Reading> {
    let cx = Cx { home, now: time::now(), today: time::date(time::now()) };
    match provider {
        "claude" => cx.claude(live),
        "codex" => cx.codex(live),
        "antigravity" => cx.antigravity(live),
        "grok" => cx.grok(live),
        "opencode" => cx.opencode(live),
        "copilot" => cx.copilot(live),
        "cursor" => cx.cursor(live),
        "openrouter" => cx.openrouter(live),
        "deepseek" => cx.deepseek(live),
        "pi" => cx.pi(),
        "amp" => cx.amp(live),
        _ => None,
    }
}

const OPENCODE_DB: &str = ".local/share/opencode/opencode.db";

/// Read-only: SQLite would otherwise create an empty database where OpenCode has none.
pub fn opencode_db(home: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open_with_flags(home.join(OPENCODE_DB), OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.busy_timeout(Duration::from_secs(2))?;
    Ok(db)
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// The JSON `url` answers with, an error's too, or None.
fn get(url: &str, headers: &[(&str, &str)]) -> Option<Value> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).http_status_as_error(false).build().into();
    let request = headers.iter().fold(agent.get(url), |r, (k, v)| r.header(*k, *v));
    json_of(&request.call().ok()?.body_mut().read_to_string().ok()?)
}

fn limits(v: &Value) -> Vec<Value> {
    v["limits"].as_array().cloned().unwrap_or_default()
}
fn plan(v: &Value) -> Option<String> {
    v["plan"].as_str().map(String::from)
}

struct Cx<'a> {
    home: &'a Path,
    now: i64,
    today: String,
}

impl Cx<'_> {
    fn text(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.home.join(path)).ok()
    }
    fn json(&self, path: &str) -> Option<Value> {
        json_of(&self.text(path)?)
    }

    /// Another tool's usage file for a provider (ai-usagebar, Omarchy), the newest if written in the last 3 minutes:
    /// a tool no longer running leaves its last numbers behind.
    fn cached(&self, names: &[&str]) -> Option<Value> {
        let paths = [".cache/ai-usagebar", ".local/state/omarchy/agents/usage", ".local/state/herdr/usage"]
            .iter()
            .flat_map(|dir| names.iter().flat_map(move |n| [format!("{dir}/{n}/usage.json"), format!("{dir}/{n}.json")]))
            .map(|p| self.home.join(p));
        let newest = paths.filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p))).max()?;
        if newest.0.elapsed().is_ok_and(|age| age > Duration::from_secs(180)) {
            return None;
        }
        json_of(&std::fs::read_to_string(newest.1).ok()?)
    }

    /// A reading from a usage endpoint alone, else from another tool's file.
    fn online(&self, name: &str, live: Option<Value>, names: &[&str], alt: &[&str]) -> Option<Reading> {
        let v = live.or_else(|| Some(parse::generic_cache(&self.cached(names)?, alt)))?;
        if plan(&v).is_none() && limits(&v).is_empty() {
            return None;
        }
        let usd = |k: &str| v[k].as_f64().unwrap_or(0.0);
        Some(Reading { plan: plan(&v).or(Some(name.into())), limits: limits(&v), cost: usd("cost"), week_cost: usd("week"), month_cost: usd("month"), ..Default::default() })
    }

    fn claude(&self, live: &mut Live) -> Option<Reading> {
        // Anthropic answers about one read every two minutes: its last answer stands until then.
        let l = live.get(120, || {
            // The CLI's own sign-in, so no token is read here. No prompt is sent and no turn is started; --safe-mode
            // keeps hooks, MCP servers and customizations out of that run.
            let bin = env("HERDR_USAGE_CLAUDE_BIN").unwrap_or("claude".into());
            let argv = [&bin, "-p", "--safe-mode", "--no-session-persistence", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"];
            let request = "{\"type\":\"control_request\",\"request_id\":\"herdr-usage\",\"request\":{\"subtype\":\"get_usage\",\"skip_behaviors\":true}}\n";
            let reply = run::ask(&argv, self.home, request, CLI_TIMEOUT, |l| json_of(l).filter(|m| m["type"] == "control_response"));
            if let Some(v) = reply.and_then(|r| parse::claude_cli(&r)) {
                return Some(v);
            }
            let (token, plan) = parse::claude_login(&self.json(".claude/.credentials.json")?)?;
            let resp = get("https://api.anthropic.com/api/oauth/usage", &[
                ("Authorization", &format!("Bearer {token}")),
                ("anthropic-beta", "oauth-2025-04-20"),
                ("Accept", "application/json"),
            ])?;
            let mut limits = parse::claude_limits(&resp);
            if !limits.is_empty() {
                limits.extend(parse::claude_extra(&resp));
            }
            Some(json!({ "plan": plan, "limits": limits, "reset": parse::claude_reset(&resp, self.now) }))
        }).unwrap_or_default();
        let mut found = limits(&l);
        let mut tier = plan(&l);
        if found.is_empty() && let Some(c) = self.cached(&["anthropic", "claude"]).map(|c| parse::claude_cache(&c)) {
            found = limits(&c);
            tier = tier.or(plan(&c));
        }
        let files = recent(&self.home.join(".claude/projects"), RECENT, &is_jsonl);
        let s = parse::claude_stats(lines(&files, &[&self.today]).iter().map(String::as_str), &self.today);
        Some(Reading { plan: tier, model: s.model, limits: found, tokens: Some(s.tokens), prompts: Some(s.prompts), reset: l["reset"].clone(), ..Default::default() })
    }

    fn codex(&self, live: &mut Live) -> Option<Reading> {
        let sessions = self.home.join(".codex/sessions");
        let mut logs = parse::CodexLogs::default();
        for path in recent(&sessions, RECENT, &is_jsonl) {
            let name = path.to_string_lossy();
            crate::files::each_line(&path, &["\"token_count\"", "\"user_message\"", "\"task_started\"", "\"turn_context\""], |l| logs.line(&name, l, &self.today));
        }
        let l = live.get(300, || {
            let bin = env("HERDR_USAGE_CODEX_BIN").unwrap_or("codex".into());
            let requests = concat!(
                "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"clientInfo\":{\"name\":\"herdr-usage\",\"version\":\"1.0\"}}}\n",
                "{\"jsonrpc\":\"2.0\",\"method\":\"initialized\"}\n",
                "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"account/rateLimits/read\",\"params\":{}}\n"
            );
            let reply = run::ask(&[&bin, "app-server"], self.home, requests, CLI_TIMEOUT, |l| json_of(l).filter(|m| m["id"] == 2));
            reply.and_then(|r| parse::codex_rpc(&r)).or_else(|| {
                let (token, account) = parse::codex_login(&self.json(".codex/auth.json")?)?;
                parse::codex_live(&get("https://chatgpt.com/backend-api/wham/usage", &[
                    ("Authorization", &format!("Bearer {token}")),
                    ("ChatGPT-Account-Id", &account),
                    ("User-Agent", "codex_cli_rs"),
                    ("Accept", "application/json"),
                ])?)
            })
        });
        // Its logs' last windows when neither answered: today's, else the last two weeks'.
        let l = l.or_else(|| {
            if logs.windows.is_object() {
                return Some(json!({ "windows": logs.windows, "credits": logs.credits }));
            }
            let mut files: Vec<PathBuf> = recent(&sessions, Duration::from_secs(14 * 86_400), &is_jsonl);
            files.sort_by_key(|p| std::cmp::Reverse(std::fs::metadata(p).and_then(|m| m.modified()).ok()));
            files.iter().take(30).find_map(|f| lines(std::slice::from_ref(f), &["\"rate_limits\":{"]).iter().rev().find_map(|l| parse::codex_snapshot(&json_of(l)?)))
        }).unwrap_or_default();
        let mut tier = plan(&l);
        let mut found = parse::codex_limits(&l["windows"], self.now);
        if found.is_empty() && let Some(c) = self.cached(&["openai", "codex"]).map(|c| parse::generic_cache(&c, &["plan_type"])) {
            found = limits(&c);
            tier = tier.or(plan(&c));
        }
        found.extend(parse::codex_credits(if l["credits"].is_null() { &logs.credits } else { &l["credits"] }));
        let s = logs.stats;
        Some(Reading { plan: tier, model: s.model, limits: found, tokens: Some(s.tokens), prompts: Some(s.prompts), reset: l["reset"].clone(), ..Default::default() })
    }

    fn antigravity(&self, live: &mut Live) -> Option<Reading> {
        let brain = recent(&self.home.join(".gemini/antigravity-cli/brain"), RECENT, &|p| p.ends_with("transcript.jsonl"));
        let chats = recent(&self.home.join(".gemini/tmp"), RECENT, &is_jsonl);
        let (brain, chats) = (lines(&brain, &[&self.today]), lines(&chats, &[&self.today]));
        let s = parse::antigravity_stats(brain.iter().map(String::as_str), chats.iter().map(String::as_str), &self.today);
        // `agy` starts every MCP server it's configured with: hundreds of MB and seconds of CPU. From `/`, so no
        // project's MCP servers or instructions load with it.
        let l = live.get(300, || {
            let out = run::output(&["agy", "-p", "/usage", "--output-format", "json"], Path::new("/"), Duration::from_secs(120))?;
            Some(json!({ "limits": parse::antigravity_probe(&json_of(&out)?) })).filter(|v| !limits(v).is_empty())
        });
        let mut found = l.as_ref().map(limits).or_else(|| Some(parse::listed(&self.cached(&["antigravity", "gemini"])?))).unwrap_or_default();
        parse::tag_primary(&mut found);
        if s.tokens == 0 && s.prompts == 0 && found.is_empty() {
            return None;
        }
        Some(Reading { plan: Some(s.model.unwrap_or("Gemini".into())), limits: found, tokens: Some(s.tokens), prompts: Some(s.prompts), ..Default::default() })
    }

    fn grok(&self, live: &mut Live) -> Option<Reading> {
        let files = recent(&self.home.join(".grok/sessions"), RECENT, &|p| p.ends_with("updates.jsonl"));
        let s = parse::grok_stats(lines(&files, &["\"turn_completed\""]).iter().map(String::as_str), &self.today);
        let l = live.get(300, || {
            let (key, user) = parse::grok_login(&self.json(".grok/auth.json")?)?;
            parse::grok_billing(&get("https://cli-chat-proxy.grok.com/v1/billing?format=credits", &[
                ("Authorization", &format!("Bearer {key}")),
                ("x-xai-token-auth", "xai-grok-cli"),
                ("x-userid", &user),
            ])?)
        }).unwrap_or_default();
        let mut found = limits(&l);
        let mut tier = plan(&l).or_else(|| parse::grok_tier(&self.json(".grok/settings_cache.json")?));
        if found.is_empty() && let Some(c) = self.cached(&["supergrok", "grok"]).map(|c| parse::grok_cache(&c)) {
            found = limits(&c);
            tier = tier.or(plan(&c));
        }
        if s.tokens == 0 && s.prompts == 0 && found.is_empty() && tier.is_none() {
            return None;
        }
        Some(Reading { plan: tier.or(s.model).or(Some("Grok".into())), limits: found, tokens: Some(s.tokens), prompts: Some(s.prompts), ..Default::default() })
    }

    fn opencode(&self, live: &mut Live) -> Option<Reading> {
        let db = opencode_db(self.home).ok();
        let l = live.get(300, || {
            let key = env("HERDR_USAGE_OPENCODE_GO_KEY")
                .or_else(|| {
                    let sql = "select value from credential where integration_id = 'opencode-go' and active = 1 limit 1";
                    json_of(&db.as_ref()?.query_row(sql, [], |r| r.get::<_, String>(0)).ok()?)?["key"].as_str().map(String::from)
                })
                .or_else(|| parse::opencode_key(&json_of(&std::fs::read_to_string(env("HERDR_USAGE_OPENCODE_GO_AUTH")?).ok()?)?))
                .or_else(|| {
                    let files = [".local/share/opencode/auth.json", ".config/opencode/auth.json", ".pi/agent/auth.json"];
                    files.iter().find_map(|p| parse::opencode_key(&self.json(p)?))
                })?;
            let (auth, org) = (format!("Bearer {key}"), env("HERDR_USAGE_OPENCODE_GO_ORG").unwrap_or_default());
            // Cloudflare refuses a client it doesn't know.
            let mut headers = vec![("Authorization", auth.as_str()), ("User-Agent", "opencode/1.0")];
            if !org.is_empty() {
                headers.push(("x-opencode-org-id", &org));
            }
            let found = parse::opencode_limits(&get("https://opencode.ai/zen/go/v1/usage", &headers)?["usage"]);
            (!found.is_empty()).then(|| json!({ "limits": found }))
        });
        let found = l.as_ref().map(limits).or_else(|| {
            let c = self.cached(&["opencode-go", "opencode"])?;
            Some(parse::opencode_limits(if c["response"]["usage"].is_null() { &c["usage"] } else { &c["response"]["usage"] }))
        }).unwrap_or_default();
        let s = db.and_then(|db| opencode_spend(&db, self.now).ok()).unwrap_or_default();
        if found.is_empty() && s.week_prompts == 0 && s.week_tokens == 0 {
            return None;
        }
        Some(Reading {
            plan: Some(if found.is_empty() { "OpenCode" } else { "OpenCode Go" }.into()),
            spend: found.is_empty(),
            limits: found,
            tokens: Some(s.tokens),
            prompts: Some(s.prompts),
            cost: s.cost,
            week_cost: s.week_cost,
            week_tokens: Some(s.week_tokens),
            week_prompts: Some(s.week_prompts),
            ..Default::default()
        })
    }

    fn copilot(&self, live: &mut Live) -> Option<Reading> {
        let l = live.get(300, || {
            let token = self.json(".config/github-copilot/hosts.json").and_then(|h| h["github.com"]["oauth_token"].as_str().map(String::from))
                .or_else(|| parse::gh_token(&self.text(".config/gh/hosts.yml")?))
                .or_else(|| run::output(&["gh", "auth", "token"], self.home, CLI_TIMEOUT).map(|t| t.trim().to_string()).filter(|t| !t.is_empty()))
                .or_else(|| env("GITHUB_TOKEN"))?;
            // Its plan and quotas, as the Copilot extension reads them.
            ["token", "Bearer"].iter().find_map(|scheme| {
                parse::copilot_user(&get("https://api.github.com/copilot_internal/user", &[
                    ("Authorization", &format!("{scheme} {token}")),
                    ("Accept", "application/json"),
                    ("Editor-Version", "vscode/1.90.0"),
                    ("User-Agent", "GitHubCopilot/1.190.0"),
                ])?)
            })
        });
        self.online("Copilot", l, &["copilot", "github-copilot"], &["sku"])
    }

    fn cursor(&self, live: &mut Live) -> Option<Reading> {
        let l = live.get(300, || {
            let token = [".cursor/auth.json", ".cursor/credentials.json"].iter().find_map(|p| parse::cursor_token(&self.json(p)?))?;
            let auth = format!("Bearer {token}");
            ["https://authenticator.cursor.sh/api/usage", "https://api2.cursor.sh/auth/stripe"].iter().find_map(|url| parse::cursor_usage(&get(url, &[("Authorization", &auth)])?))
        });
        self.online("Cursor", l, &["cursor"], &["membershipType"])
    }

    /// An API key from its key file, else the environment. A JSON file without a key is none.
    fn api_key(&self, paths: &[&str], name: &str) -> Option<String> {
        paths.iter().find_map(|p| self.text(p)).map_or_else(|| env(name), |t| parse::key_from(&t))
    }

    fn openrouter(&self, live: &mut Live) -> Option<Reading> {
        let l = live.get(300, || {
            let auth = format!("Bearer {}", self.api_key(&[".config/openrouter/key.txt", ".openrouter/auth.json"], "OPENROUTER_API_KEY")?);
            let ask = |url| get(url, &[("Authorization", &auth)]);
            parse::openrouter_usage(&ask("https://openrouter.ai/api/v1/auth/key")?, &ask("https://openrouter.ai/api/v1/credits").unwrap_or_default())
        });
        self.online("OpenRouter", l, &["openrouter"], &[])
    }

    fn deepseek(&self, live: &mut Live) -> Option<Reading> {
        let l = live.get(300, || {
            let key = self.api_key(&[".config/deepseek/key.txt", ".deepseek/auth.json"], "DEEPSEEK_API_KEY")?;
            parse::deepseek_usage(&get("https://api.deepseek.com/user/balance", &[("Authorization", &format!("Bearer {key}"))])?)
        });
        self.online("DeepSeek", l, &["deepseek"], &[])
    }

    fn pi(&self) -> Option<Reading> {
        let files = recent(&self.home.join(".pi/agent/sessions"), Duration::from_secs(8 * 86_400), &is_jsonl);
        parse::pi_usage(lines(&files, &["\"type\":\"message\""]).iter().map(String::as_str), &self.today, time::week_start(self.now))
    }

    /// Amp's credit balances and today's tokens (UTC, as the other agents' days are).
    fn amp(&self, live: &mut Live) -> Option<Reading> {
        let l = live.get(300, || {
            let start = self.now.div_euclid(time::DAY) * time::DAY;
            let out = run::output(&["amp", "usage", "--start", &time::iso(start), "--end", &time::iso(start + time::DAY)], self.home, Duration::from_secs(60))?;
            let r = parse::amp_usage(&out)?;
            Some(json!({ "plan": r.plan, "limits": r.limits, "tokens": r.tokens, "cost": r.cost }))
        })?;
        Some(Reading { plan: plan(&l), limits: limits(&l), tokens: l["tokens"].as_u64(), cost: l["cost"].as_f64().unwrap_or(0.0), ..Default::default() })
    }
}

#[derive(Default, Debug, PartialEq)]
struct Spend {
    prompts: u64,
    tokens: u64,
    cost: f64,
    week_prompts: u64,
    week_tokens: u64,
    week_cost: f64,
}

/// Today's and the week's prompts, tokens and cost. During OpenCode's v1→v2 migration both stores can hold the same
/// rows: v2's sessions win and their v1 copies are left out, so nothing is counted twice. v1's compaction requests
/// and synthetic continuations aren't the person's prompts.
fn opencode_spend(db: &Connection, now: i64) -> rusqlite::Result<Spend> {
    let has = |table: &str| db.query_row("select count(*) from sqlite_master where type = 'table' and name = ?1", [table], |r| r.get::<_, i64>(0)).is_ok_and(|n| n > 0);
    let (today, week) = (now.div_euclid(time::DAY) * time::DAY, time::week_start(now));
    let mut s = Spend::default();
    let mut add = |from: &str, role: &str| -> rusqlite::Result<()> {
        let tokens = ["input", "output", "reasoning", "cache.write"].map(|k| format!("coalesce(json_extract(m.data, '$.tokens.{k}'), 0)")).join(" + ");
        let sql = format!(
            "select m.time_created >= {today}, {role} = 'user', count(*), coalesce(sum({tokens}), 0), coalesce(sum(json_extract(m.data, '$.cost')), 0.0)
             from {from} and m.time_created >= {week} and {role} in ('user', 'assistant') group by 1, 2"
        );
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let (is_today, user): (bool, bool) = (r.get(0)?, r.get(1)?);
            let (n, tokens, cost) = (r.get::<_, i64>(2)? as u64, r.get::<_, f64>(3)? as u64, r.get::<_, f64>(4)?);
            if user {
                s.week_prompts += n;
                s.prompts += if is_today { n } else { 0 };
            } else {
                s.week_tokens += tokens;
                s.week_cost += cost;
                if is_today {
                    s.tokens += tokens;
                    s.cost += cost;
                }
            }
        }
        Ok(())
    };
    let v2 = has("session_message");
    if v2 {
        add("session_message m where 1", "m.type")?;
    }
    if has("message") {
        let mut from = "message m where 1".to_string();
        if v2 {
            from += &format!(" and not exists (select 1 from session_message sm where sm.session_id = m.session_id and sm.time_created >= {week})");
        }
        if has("part") {
            let part = "select 1 from part p where p.session_id = m.session_id and p.message_id = m.id and json_valid(p.data) and";
            from += &format!(
                " and not exists ({part} json_extract(p.data, '$.type') = 'compaction')
                  and (not exists ({part} coalesce(json_extract(p.data, '$.synthetic'), 0) = 1)
                    or exists ({part} json_extract(p.data, '$.type') in ('text', 'file')
                      and coalesce(json_extract(p.data, '$.synthetic'), 0) = 0 and coalesce(json_extract(p.data, '$.ignored'), 0) = 0))"
            );
        }
        add(&from, "json_extract(m.data, '$.role')")?;
    }
    Ok(s)
}
