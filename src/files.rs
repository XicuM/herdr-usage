//! Reading the agents' files: recent ones under a folder, line by line, without holding a whole one in memory.

use memchr::memmem;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The files under `dir` that `keep` accepts, written within `age`. Links aren't followed.
pub fn recent(dir: &Path, age: Duration, keep: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let since = SystemTime::now().checked_sub(age).unwrap_or(SystemTime::UNIX_EPOCH);
    let (mut found, mut dirs) = (Vec::new(), vec![dir.to_path_buf()]);
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let Ok(kind) = e.file_type() else { continue };
            let path = e.path();
            if kind.is_dir() {
                dirs.push(path);
            } else if kind.is_file() && keep(&path) && e.metadata().and_then(|m| m.modified()).is_ok_and(|at| at >= since) {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

pub fn is_jsonl(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "jsonl")
}

/// Calls `f` with each line of `path` that holds one of `needles`, so only those are parsed: most of a transcript
/// is tool output.
pub fn each_line(path: &Path, needles: &[&str], mut f: impl FnMut(&str)) {
    let Ok(file) = File::open(path) else { return };
    let finders: Vec<_> = needles.iter().map(|n| memmem::Finder::new(n.as_bytes())).collect();
    let mut reader = BufReader::with_capacity(1 << 18, file);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
        if finders.iter().any(|x| x.find(&line).is_some()) {
            f(&String::from_utf8_lossy(&line));
        }
        line.clear();
    }
}

/// The lines of `files` holding one of `needles`.
pub fn lines(files: &[PathBuf], needles: &[&str]) -> Vec<String> {
    let mut all = Vec::new();
    for path in files {
        each_line(path, needles, |l| all.push(l.trim_end().to_string()));
    }
    all
}
