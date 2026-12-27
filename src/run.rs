//! Running the agents' own programs, each with a deadline, and everything it started ended with it.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// A program in its own process group, ended with the group when dropped.
struct Group(Child);
impl Drop for Group {
    fn drop(&mut self) {
        // SAFETY: a plain syscall; the child isn't reaped yet unless it exited, and its group is its own.
        unsafe { libc::killpg(self.0.id() as i32, libc::SIGKILL) };
        let _ = self.0.wait();
    }
}

fn spawn(argv: &[&str], cwd: &Path, stdin: Stdio) -> Option<Group> {
    Command::new(argv[0]).args(&argv[1..]).current_dir(cwd).stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0).spawn().ok().map(Group)
}

/// What `argv` printed, or None when it failed or took too long.
pub fn output(argv: &[&str], cwd: &Path, timeout: Duration) -> Option<String> {
    let mut child = spawn(argv, cwd, Stdio::null())?;
    let mut stdout = child.0.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        let _ = tx.send(out);
    });
    let end = Instant::now() + timeout;
    // Its exit, not its output's end: something it leaves running may hold that open.
    let status = loop {
        match child.0.try_wait().ok()? {
            Some(status) => break status,
            None if Instant::now() >= end => return None,
            None => std::thread::sleep(Duration::from_millis(30)),
        }
    };
    drop(child);
    let out = rx.recv_timeout(Duration::from_secs(2)).ok()?;
    status.success().then(|| String::from_utf8_lossy(&out).into_owned())
}

/// Sends `requests` to `argv`, holding its input open, and returns the first line it answers that `wanted` accepts.
pub fn ask<T>(argv: &[&str], cwd: &Path, requests: &str, timeout: Duration, wanted: impl Fn(&str) -> Option<T>) -> Option<T> {
    let mut child = spawn(argv, cwd, Stdio::piped())?;
    let mut stdin = child.0.stdin.take()?;
    stdin.write_all(requests.as_bytes()).ok()?;
    let stdout = child.0.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let end = Instant::now() + timeout;
    loop {
        let line = rx.recv_timeout(end.saturating_duration_since(Instant::now())).ok()?;
        if let Some(found) = wanted(&line) {
            return Some(found);
        }
    }
}
