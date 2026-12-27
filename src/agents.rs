//! The coding agents installed on this machine, for a client's new-tab menu.

use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Its key, name and command, in the order a menu lists them.
const AGENTS: [(&str, &str, &str); 15] = [
    ("claude", "Claude Code", "claude"),
    ("codex", "Codex", "codex"),
    ("antigravity", "Antigravity", "agy"),
    ("opencode", "OpenCode", "opencode"),
    ("gemini", "Gemini CLI", "gemini"),
    ("cursor", "Cursor", "cursor-agent"),
    ("copilot", "Copilot", "copilot"),
    ("grok", "Grok", "grok"),
    ("amp", "Amp", "amp"),
    ("pi", "Pi", "pi"),
    ("devin", "Devin", "devin"),
    ("kimi", "Kimi", "kimi"),
    ("kiro", "Kiro", "kiro-cli"),
    ("maki", "Maki", "maki"),
    ("qwen", "Qwen Code", "qwen"),
];

fn is_program(path: &Path) -> bool {
    path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// `{ key, name, installed, run }` for each agent found in `dirs`: the shape Herdr's own new-tab menu keeps. `run`
/// starts it by name when `on_path` has it, else by its full path.
pub fn installed(dirs: &[PathBuf], on_path: &[PathBuf]) -> Vec<Value> {
    AGENTS
        .iter()
        .filter_map(|(key, name, command)| {
            let dir = dirs.iter().find(|d| is_program(&d.join(command)))?;
            let path = dir.join(command).to_string_lossy().into_owned();
            let mut run = vec![if on_path.contains(dir) { command.to_string() } else { path.clone() }];
            // herdr-core asks for this: with its daemon, Codex runs its commands outside the terminal. Older ones
            // don't know the option and wouldn't start.
            if *key == "codex" && crate::run::output(&[&path, "--help"], dir, Duration::from_secs(5)).is_some_and(|h| h.contains("--no-daemon")) {
                run.push("--no-daemon".into());
            }
            Some(json!({ "key": key, "name": name, "installed": true, "run": run }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_programs_by_name_or_full_path() {
        let base = std::env::temp_dir().join(format!("herdr-usage-agents-{}", std::process::id()));
        let (path, other) = (base.join("path"), base.join("other"));
        let program = |file: PathBuf, text: &str, mode| {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, text).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        program(path.join("claude"), "", 0o755);
        program(path.join("grok"), "not a program", 0o644);
        program(other.join("agy"), "", 0o755);
        program(other.join("codex"), "#!/bin/sh\necho '  --no-daemon  run in the foreground'\n", 0o755);
        let found = installed(&[path.clone(), other.clone()], &[path]);
        let run = |i: usize| found[i]["run"].clone();
        assert_eq!(found.iter().map(|a| a["key"].as_str().unwrap()).collect::<Vec<_>>(), ["claude", "codex", "antigravity"]);
        assert_eq!(run(0), json!(["claude"]));
        assert_eq!(run(1), json!([other.join("codex"), "--no-daemon"]));
        assert_eq!(run(2), json!([other.join("agy")]));
        std::fs::remove_dir_all(base).unwrap();
    }
}
