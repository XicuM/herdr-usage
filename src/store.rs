//! What was last read, on disk, so every client (the mod, a phone, a terminal) shares one reading and one throttle.
//! One file per provider in `~/.local/state/herdr-usage`, with a lock held while it's read again: whoever waits for
//! the lock finds the new reading and doesn't ask twice. Numbers only, never a token.

use crate::insights::{self, Reading};
use crate::{sources, time, turns};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// A reading is taken again after this long. The slow sources behind it have their own, longer times.
const ENTRY_TTL: i64 = 30_000;
const INSIGHTS_TTL: i64 = 5 * 60_000;

/// A slow or rate-limited source's last answer: `{ at, value }`.
pub struct Live(pub Value);
impl Live {
    /// The last answer, asked again after `ttl` seconds. A refusal also stands that long, so a failing source isn't
    /// asked more often than a working one.
    pub fn get(&mut self, ttl: i64, ask: impl FnOnce() -> Option<Value>) -> Option<Value> {
        let age = time::now() - self.0["at"].as_i64().unwrap_or(0);
        if !(0..ttl * 1000).contains(&age) {
            let value = ask();
            self.0 = json!({ "at": time::now(), "value": value });
        }
        Some(self.0["value"].clone()).filter(|v| !v.is_null())
    }
}

pub struct Store {
    home: PathBuf,
    dir: PathBuf,
}

impl Store {
    pub fn new(home: PathBuf, state: Option<PathBuf>) -> io::Result<Self> {
        let dir = state.filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".local/state")).join("herdr-usage");
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        Ok(Self { home, dir })
    }

    fn load(&self, file: &str) -> Value {
        fs::read(self.dir.join(file)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    /// Written beside and moved into place, so a reader never sees half a file.
    fn save(&self, file: &str, value: &Value) -> io::Result<()> {
        let tmp = self.dir.join(format!("{file}.tmp"));
        let mut f = fs::OpenOptions::new().create(true).write(true).truncate(true).mode(0o600).open(&tmp)?;
        io::Write::write_all(&mut f, value.to_string().as_bytes())?;
        fs::rename(tmp, self.dir.join(file))
    }
    fn lock(&self, name: &str) -> io::Result<File> {
        let f = fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(self.dir.join(format!("{name}.lock")))?;
        f.lock()?;
        Ok(f)
    }

    /// A provider's entry as clients take it: `{ at, usage, limitsAt, failed }`, `null` when never read.
    pub fn cached(&self, provider: &str) -> Value {
        self.load(&format!("{provider}.json"))["entry"].take()
    }

    /// A provider's entry, read again when it's old.
    pub fn entry(&self, provider: &str) -> io::Result<Value> {
        let fresh = |e: &Value| (0..ENTRY_TTL).contains(&(time::now() - e["at"].as_i64().unwrap_or(0)));
        let entry = self.cached(provider);
        if fresh(&entry) {
            return Ok(entry);
        }
        let _lock = self.lock(provider)?;
        let file = format!("{provider}.json");
        let mut state = self.load(&file);
        if fresh(&state["entry"]) {
            return Ok(state["entry"].take());
        }
        let mut live = Live(state["live"].take());
        let usage = sources::read(provider, &self.home, &mut live).and_then(crate::parse::Reading::json);
        let mut history = self.history(&state, provider);
        let now = time::now();
        if let Some(r) = usage.as_ref().and_then(|u| insights::weekly_reading(u["limits"].as_array()?, now)) {
            insights::add_reading(&mut history, r);
        }
        let entry = merge(&state["entry"], usage, now);
        self.save(&file, &json!({ "entry": entry, "live": live.0, "history": history }))?;
        Ok(entry)
    }

    /// The weekly-limit readings kept so far; on the first run, the ones the mod kept before this binary did.
    fn history(&self, state: &Value, provider: &str) -> Vec<Reading> {
        let list = |v: &Value| serde_json::from_value::<Vec<(i64, f64, f64)>>(v.clone()).ok().map(|l| l.into_iter().map(|(at, p, r)| (at, p, r as i64)).collect());
        list(&state["history"]).unwrap_or_else(|| {
            let shared = fs::read(self.home.join(".config/herdr-app/shared.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
            shared.and_then(|s| list(&s["herdr-usage.history.v1"][provider])).unwrap_or_default()
        })
    }

    /// A provider's last seven days: `{ at, data }`.
    pub fn insights(&self, provider: &str) -> io::Result<Value> {
        let file = format!("{provider}.insights.json");
        let fresh = |e: &Value| (0..INSIGHTS_TTL).contains(&(time::now() - e["at"].as_i64().unwrap_or(0)));
        let old = self.load(&file);
        if fresh(&old) {
            return Ok(old);
        }
        let _lock = self.lock(&format!("{provider}.insights"))?;
        let old = self.load(&file);
        if fresh(&old) {
            return Ok(old);
        }
        let history = self.history(&self.load(&format!("{provider}.json")), provider);
        let data = insights::of(&turns::read(provider, &self.home), &history, time::now());
        let new = json!({ "at": time::now(), "data": data });
        self.save(&file, &new)?;
        Ok(new)
    }

    pub fn home(&self) -> &Path {
        &self.home
    }
}

/// A new reading merged with the last entry: a provider that didn't answer keeps its last limits, and when they were
/// read, and says it failed.
fn merge(old: &Value, fresh: Option<Value>, now: i64) -> Value {
    let has = |u: &Value| u["limits"].as_array().is_some_and(|l| !l.is_empty());
    let had = has(&old["usage"]) && old["limitsAt"].is_number();
    match fresh {
        None => json!({ "at": now, "usage": old["usage"], "limitsAt": old["limitsAt"], "failed": true }),
        Some(u) if has(&u) => json!({ "at": now, "usage": u, "limitsAt": now, "failed": false }),
        Some(mut u) if had => {
            let failed = u["spend"] != true;
            u["limits"] = old["usage"]["limits"].clone();
            json!({ "at": now, "usage": u, "limitsAt": old["limitsAt"], "failed": failed })
        }
        Some(u) => json!({ "at": now, "usage": u, "limitsAt": null, "failed": false }),
    }
}
