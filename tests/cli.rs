//! The program as its clients run it: in a home of its own, with stand-ins for the agents' CLIs. Nothing here reaches
//! the network: no home has a sign-in.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct Home(PathBuf);
impl Home {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("herdr-usage-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn write(&self, path: &str, text: &str) {
        let file = self.0.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    fn program(&self, name: &str, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        let path = format!(".local/bin/{name}");
        self.write(&path, &format!("#!/bin/sh\n{script}\n"));
        std::fs::set_permissions(self.0.join(path), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_herdr-usage"));
        c.args(args).env_clear().env("HOME", &self.0).env("PATH", "/usr/bin:/bin");
        c
    }
    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }
    fn json(&self, args: &[&str]) -> Value {
        let out = self.run(args);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn text(&self, path: &str) -> String {
        std::fs::read_to_string(self.0.join(path)).unwrap_or_default()
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn jsonl(lines: &[Value]) -> String {
    lines.iter().map(|l| format!("{l}\n")).collect()
}
/// Now, as the transcripts write it.
fn now() -> String {
    let out = Command::new("date").args(["-u", "+%Y-%m-%dT%H:%M:%SZ"]).output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().into()
}
fn millis() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

const CLAUDE: &str = r#"read -r request
echo asked >> "$HOME/asked"
case $request in *get_usage*) ;; *) exit 1 ;; esac
sleep 0.3
echo '{"type":"system"}'
echo '{"type":"control_response","response":{"subtype":"success","response":{"subscription_type":"max","rate_limits":{"limits":[{"kind":"session","percent":25,"resets_at":"2999-01-01T00:00:00Z"},{"kind":"weekly_all","percent":60,"resets_at":"2999-01-01T00:00:00Z"}]}}}}'
sleep 60 &
echo $! > "$HOME/child"
wait"#;

fn claude_home(name: &str) -> Home {
    let home = Home::new(name);
    home.program("claude", CLAUDE);
    let at = now();
    home.write(".claude/projects/p/s.jsonl", &jsonl(&[
        json!({ "type": "user", "timestamp": at, "cwd": "/w/app", "message": { "content": "a secret prompt" } }),
        json!({ "type": "assistant", "timestamp": at, "cwd": "/w/app", "message": { "id": "msg_1", "model": "claude-opus-5-5",
            "content": [{ "type": "tool_use", "name": "Bash", "input": { "command": "cat secret" } }],
            "usage": { "input_tokens": 5, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 2000, "output_tokens": 30 } } }),
    ]));
    home
}

#[test]
fn reads_claude_through_its_cli_and_ends_what_it_started() {
    let home = claude_home("claude");
    let e = &home.json(&["read", "claude-code", "--json"])["claude"];
    assert_eq!((&e["failed"], &e["usage"]["tier_label"]), (&json!(false), &json!("Max")));
    assert_eq!((&e["usage"]["today_tokens"], &e["usage"]["today_prompts"]), (&json!(135), &json!(1)));
    assert_eq!(e["usage"]["limits"][0], json!({ "label": "Session (5-hour)", "percent": 0.25, "resets_at": "2999-01-01T00:00:00Z", "duration_s": 18000 }));
    std::thread::sleep(Duration::from_millis(200));
    let child = home.text("child");
    if !child.trim().is_empty() && Path::new("/proc/self").exists() {
        let state = std::fs::read_to_string(format!("/proc/{}/stat", child.trim())).unwrap_or_default();
        assert!(state.is_empty() || state.contains(") Z"), "left running: {state}");
    }
    let text = String::from_utf8(home.run(&["claude"]).stdout).unwrap();
    assert!(text.starts_with("Claude · Max") && text.contains("75% left"), "{text}");
}

#[test]
fn clients_at_once_share_one_question() {
    let home = claude_home("shared");
    let running: Vec<_> = (0..5).map(|_| home.command(&["read", "claude", "--json"]).stdout(std::process::Stdio::piped()).spawn().unwrap()).collect();
    let answers: Vec<Value> = running.into_iter().map(|c| serde_json::from_slice(&c.wait_with_output().unwrap().stdout).unwrap()).collect();
    assert!(answers.iter().all(|a| *a == answers[0] && a["claude"]["limitsAt"].is_number()));
    assert_eq!(home.text("asked").lines().count(), 1);
}

#[test]
fn a_refused_read_keeps_the_last_limits_and_says_so() {
    let home = claude_home("refused");
    home.program("claude", "echo asked >> \"$HOME/asked\"; exit 1");
    let limits = json!([{ "label": "Session (5-hour)", "percent": 0.4, "resets_at": "2999-01-01T00:00:00Z" }]);
    home.write(".local/state/herdr-usage/claude.json", &json!({ "entry": { "at": 1000, "limitsAt": 1000, "failed": false, "usage": { "tier_label": "Max", "limits": limits } } }).to_string());
    let e = &home.json(&["read", "claude", "--json"])["claude"];
    assert_eq!((&e["failed"], &e["limitsAt"], &e["usage"]["limits"]), (&json!(true), &json!(1000), &limits));
    assert_eq!(e["usage"]["today_tokens"], 135);
    assert!(e["at"].as_i64().unwrap() > 1000);
    // A refusal is throttled as an answer is.
    let state: Value = serde_json::from_str(&home.text(".local/state/herdr-usage/claude.json")).unwrap();
    let mut old = state.clone();
    old["entry"]["at"] = json!(1000);
    home.write(".local/state/herdr-usage/claude.json", &old.to_string());
    home.json(&["read", "claude", "--json"]);
    assert_eq!(home.text("asked").lines().count(), 1);
}

#[test]
fn reads_codex_through_its_app_server_else_its_logs() {
    let home = Home::new("codex");
    let at = now();
    home.write(".codex/sessions/2026/r.jsonl", &jsonl(&[
        json!({ "timestamp": at, "type": "turn_context", "payload": { "cwd": "/w/x", "model": "gpt-6.1-sol" } }),
        json!({ "timestamp": at, "type": "event_msg", "payload": { "type": "task_started" } }),
        json!({ "timestamp": at, "type": "response_item", "payload": { "type": "function_call", "name": "exec", "arguments": "{}" } }),
        json!({ "timestamp": at, "type": "event_msg", "payload": { "type": "token_count",
            "info": { "total_token_usage": { "total_tokens": 900 }, "last_token_usage": { "input_tokens": 800, "cached_input_tokens": 600, "output_tokens": 100 } },
            "rate_limits": { "primary": { "used_percent": 3.0, "window_minutes": 300, "resets_at": 32472144000i64 }, "secondary": { "used_percent": 41.5, "window_minutes": 10080, "resets_at": 32472144000i64 } } } }),
    ]));
    let logged = &home.json(&["read", "codex", "--json"])["codex"]["usage"];
    assert_eq!((&logged["limits"][0]["percent"], &logged["today_tokens"], &logged["today_prompts"]), (&json!(0.03), &json!(900), &json!(1)));

    std::fs::remove_dir_all(home.0.join(".local/state")).unwrap();
    home.program("codex", r#"[ "$1" = app-server ] || exit 1
while read -r line; do case $line in
  *'"id":1'*) echo '{"id":1,"result":{}}' ;;
  *rateLimits/read*) echo '{"id":2,"result":{"rateLimits":{"limitId":"codex","planType":"plus","primary":{"usedPercent":50,"windowDurationMins":300}}}}' ;;
esac; done"#);
    let asked = &home.json(&["read", "codex", "--json"])["codex"]["usage"];
    assert_eq!((&asked["tier_label"], &asked["limits"][0]["percent"]), (&json!("Plus"), &json!(0.5)));

    let week = &home.json(&["insights", "codex"])["data"];
    let today = &week["days"][6];
    assert_eq!((&today["tokens"], &today["prompts"], &week["sessions"][0]["project"]), (&json!(300), &json!(1), &json!("x")));
}

#[test]
fn insights_hold_no_prompt_and_no_command() {
    let home = claude_home("insights");
    let r = home.json(&["insights", "claude"]);
    assert_eq!((&r["data"]["days"][6]["tokens"], &r["data"]["sessions"][0]["project"]), (&json!(135), &json!("app")));
    assert!(!r.to_string().contains("secret"));
    assert_eq!(home.json(&["insights", "claude"]), r, "kept for five minutes");
    assert_eq!(home.run(&["insights", "pi"]).status.code(), Some(2));
}

#[test]
fn takes_over_the_weekly_readings_the_mod_kept() {
    let home = claude_home("history");
    let (day, reset) = (86_400_000, 32_472_144_000_000i64);
    let t = millis();
    home.write(".config/herdr-app/shared.json", &json!({ "herdr-usage.history.v1": { "claude": [[t - 2 * day, 10.0, reset], [t - day, 30.0, reset]] } }).to_string());
    home.json(&["read", "claude", "--json"]);
    let days = home.json(&["insights", "claude"])["data"]["days"].clone();
    assert_eq!((&days[5]["pct"], &days[6]["pct"]), (&json!(20.0), &json!(30.0)));
}

#[test]
fn opencode_counts_each_message_once_across_its_two_stores() {
    let home = Home::new("opencode");
    let path = ".local/share/opencode/opencode.db";
    home.write(path, "");
    let db = rusqlite::Connection::open(home.0.join(path)).unwrap();
    let t = millis();
    let reply = json!({ "role": "assistant", "cost": 0.5, "model": { "id": "m" }, "tokens": { "input": 100, "output": 20, "reasoning": 5, "cache": { "read": 1000, "write": 10 } } });
    db.execute_batch("create table session_message (id, session_id, type, time_created, data); create table session_v2 (id, directory);
        create table message (id, session_id, time_created, data); create table part (session_id, message_id, data);").unwrap();
    for (id, session, kind, data) in [("1", "new", "user", json!({})), ("2", "new", "assistant", reply.clone())] {
        db.execute("insert into session_message values (?1, ?2, ?3, ?4, ?5)", (id, session, kind, t, data.to_string())).unwrap();
    }
    db.execute("insert into session_v2 values ('new', '/w/site')", ()).unwrap();
    // "new" again (a copy), an older session of its own, and a compaction request nobody typed.
    for (id, session, data) in [("2", "new", reply.clone()), ("3", "old", json!({ "role": "user" })), ("4", "old", reply), ("5", "old", json!({ "role": "user" }))] {
        db.execute("insert into message values (?1, ?2, ?3, ?4)", (id, session, t, data.to_string())).unwrap();
    }
    db.execute("insert into part values ('old', '5', '{\"type\":\"compaction\"}')", ()).unwrap();
    drop(db);
    let u = &home.json(&["read", "opencode", "--json"])["opencode"]["usage"];
    assert_eq!(*u, json!({ "tier_label": "OpenCode", "limits": [], "today_tokens": 270, "today_prompts": 2, "week_tokens": 270, "week_prompts": 2, "today_cost": 1.0, "week_cost": 1.0, "spend": true }));
    let week = &home.json(&["insights", "opencode"])["data"];
    assert_eq!((&week["usd"], &week["sessions"][0]["project"]), (&json!(0.5), &json!("site")));
}

#[test]
fn says_what_is_wrong() {
    let home = Home::new("errors");
    for args in [&["read", "nonsense"][..], &["--nope"], &["insights"]] {
        let out = home.run(args);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stderr.starts_with(b"herdr-usage: "));
    }
    assert_eq!(home.json(&["--json"]), json!({}));
    assert_eq!(home.json(&["read", "claude", "--cached", "--json"]), json!({ "claude": null }));
}

#[test]
fn finds_an_agent_outside_the_path() {
    let home = claude_home("agents");
    // Whatever else this computer has installed is listed too.
    let agents = home.json(&["agents", "--json"]);
    assert_eq!(agents[0], json!({ "key": "claude", "name": "Claude Code", "installed": true, "run": [home.0.join(".local/bin/claude")] }));
}
