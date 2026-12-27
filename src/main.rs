//! Quota left on each AI account this machine's agents use. Clients (the Herdr mod, herdr-mobile) run it and read
//! its JSON; in a terminal it prints the same as text.

mod agents;
mod files;
mod insights;
mod parse;
mod run;
mod show;
mod sources;
mod store;
mod time;
mod turns;

use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "\
herdr-usage: quota left on each AI account your agents use

  herdr-usage [read] [provider...]   limits, resets and today's spend; every provider found here by default
      --json                         as JSON: { provider: { at, usage, limitsAt, failed } }
      --cached                       the last reading, without taking a new one
  herdr-usage insights <provider>    the last seven days as JSON: { at, data }
  herdr-usage providers              the providers found on this machine
  herdr-usage agents [--json]        the agents installed here and how to start each: [{ key, name, installed, run }]
  herdr-usage --version

Providers: claude codex antigravity grok opencode copilot cursor openrouter deepseek pi amp (an agent's name works too)
Readings are kept in ~/.local/state/herdr-usage and shared by everything that asks.
";

fn main() -> ExitCode {
    match command(std::env::args().skip(1).collect()) {
        Ok(out) => {
            use std::io::Write;
            // A closed pipe (`| head`) isn't an error.
            let _ = std::io::stdout().write_all(out.as_bytes());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("herdr-usage: {e}");
            ExitCode::from(2)
        }
    }
}

fn provider(name: &str) -> Result<&'static str, String> {
    parse::provider_of(name).ok_or_else(|| format!("unknown provider '{name}' (see --help)"))
}

fn command(args: Vec<String>) -> Result<String, String> {
    let (flags, words): (Vec<&str>, Vec<&str>) = args.iter().map(String::as_str).partition(|a| a.starts_with('-'));
    if let Some(bad) = flags.iter().find(|f| !["--json", "--cached", "--help", "-h", "--version", "-V"].contains(f)) {
        return Err(format!("unknown option '{bad}' (see --help)"));
    }
    let on = |f: &str| flags.contains(&f);
    if on("--help") || on("-h") || words.first() == Some(&"help") {
        return Ok(HELP.into());
    }
    if on("--version") || on("-V") {
        return Ok(format!("herdr-usage {}\n", env!("CARGO_PKG_VERSION")));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute()).ok_or("$HOME isn't set")?;
    let (dirs, on_path) = find_programs(&home);
    let store = store::Store::new(home, std::env::var_os("XDG_STATE_HOME").map(PathBuf::from)).map_err(|e| format!("can't keep readings: {e}"))?;
    let found = || parse::PROVIDERS.iter().map(|p| p.0).filter(|p| sources::present(p, store.home())).collect::<Vec<_>>();
    match words.split_first() {
        Some((&"providers", [])) => Ok(found().iter().map(|p| format!("{p}\n")).collect()),
        Some((&"agents", [])) => {
            let list = agents::installed(&dirs, &on_path);
            Ok(if on("--json") {
                format!("{}\n", Value::Array(list))
            } else {
                list.iter().map(|a| format!("{}\n", a["name"].as_str().unwrap_or(""))).collect()
            })
        }
        Some((&"insights", [name])) => {
            let p = provider(name)?;
            if !insights::PROVIDERS.contains(&p) {
                return Err(format!("{p} records no model calls to look into"));
            }
            store.insights(p).map(|v| format!("{v}\n")).map_err(|e| e.to_string())
        }
        Some((&"insights", _)) => Err("insights takes one provider".into()),
        _ => {
            let names = if words.first() == Some(&"read") { &words[1..] } else { &words[..] };
            let mut asked = names.iter().map(|n| provider(n)).collect::<Result<Vec<_>, _>>()?;
            if asked.is_empty() {
                asked = found();
            }
            let entries = read(&store, &asked, on("--cached"));
            Ok(if on("--json") { format!("{}\n", Value::Object(entries)) } else { show::text(&entries, time::now()) })
        }
    }
}

/// Each provider's entry, read side by side: one slow CLI doesn't hold up the rest.
fn read(store: &store::Store, asked: &[&'static str], cached: bool) -> Map<String, Value> {
    std::thread::scope(|s| {
        let reads: Vec<_> = asked.iter().map(|p| (*p, s.spawn(|| if cached { Ok(store.cached(p)) } else { store.entry(p) }))).collect();
        reads
            .into_iter()
            .map(|(p, r)| {
                let error = match r.join() {
                    Ok(Ok(entry)) => return (p.to_string(), entry),
                    Ok(Err(e)) => e.to_string(),
                    Err(_) => "the reader crashed".into(),
                };
                let mut entry = store.cached(p);
                if entry.is_null() {
                    entry = json!({ "at": time::now(), "usage": null, "limitsAt": null });
                }
                entry["failed"] = json!(true);
                entry["error"] = json!(error);
                (p.to_string(), entry)
            })
            .collect()
    })
}

/// Adds the folders agents install their CLIs in to the PATH: a service or a desktop app starts with a bare one. Gives
/// all of them, and those that were on it.
fn find_programs(home: &std::path::Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let on_path: Vec<PathBuf> = std::env::split_paths(&path).collect();
    let mut dirs = on_path.clone();
    let own = [".local/bin", ".npm-global/bin", ".bun/bin", ".amp/bin", ".opencode/bin"].map(|d| home.join(d));
    for d in own.into_iter().chain(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from)) {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    if let Ok(joined) = std::env::join_paths(&dirs) {
        // SAFETY: called before any thread starts.
        unsafe { std::env::set_var("PATH", joined) };
    }
    (dirs, on_path)
}
