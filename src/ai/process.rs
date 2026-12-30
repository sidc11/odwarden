//! Runs a program with a time limit and makes sure that nothing of it stays.
//!
//! The program gets its own process group, so that everything it starts can be
//! stopped with it.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};

/// More output than this is not an answer.
const MAX_OUTPUT: u64 = 10 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(20);
/// Time to end by itself after a request to stop.
const GRACE: Duration = Duration::from_millis(1500);

pub struct Finished {
    pub stdout: String,
    pub stderr: String,
    pub end: End,
}

#[derive(Debug, PartialEq, Eq)]
pub enum End {
    /// It ended by itself; whether it reported success.
    Exited(bool),
    Timeout,
    Stopped,
    /// It could not be started.
    Failed(ErrorKind),
}

pub fn run(command: &mut Command, input: &str, timeout: Duration, stop: &AtomicBool) -> Finished {
    let spawned = command
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            return Finished {
                stdout: String::new(),
                stderr: error.to_string(),
                end: End::Failed(error.kind()),
            };
        }
    };
    let stdout = read(child.stdout.take());
    let stderr = read(child.stderr.take());
    if let Some(mut stdin) = child.stdin.take() {
        let input = input.as_bytes().to_vec();
        // It may end without reading everything, which is not an error here.
        thread::spawn(move || stdin.write_all(&input));
    }
    let end = wait(&mut child, timeout, stop);
    Finished {
        stdout: collect(&stdout),
        stderr: collect(&stderr),
        end,
    }
}

fn wait(child: &mut Child, timeout: Duration, stop: &AtomicBool) -> End {
    let group = Pid::from_child(child);
    let start = Instant::now();
    let early = loop {
        if has_ended(group) {
            break None;
        }
        if stop.load(Ordering::Relaxed) {
            break Some(End::Stopped);
        }
        if start.elapsed() >= timeout {
            break Some(End::Timeout);
        }
        thread::sleep(POLL);
    };
    if early.is_some() {
        let _ = kill_process_group(group, Signal::TERM);
        let asked = Instant::now();
        while !has_ended(group) && asked.elapsed() < GRACE {
            thread::sleep(POLL);
        }
    }
    // Also after a normal end, for anything it left behind. The program is not
    // removed from the process table yet, so the number still belongs to it.
    let _ = kill_process_group(group, Signal::KILL);
    let status = child.wait();
    early.unwrap_or_else(|| End::Exited(status.is_ok_and(|status| status.success())))
}

/// Whether the program ended. It stays in the process table until `Child::wait`.
fn has_ended(pid: Pid) -> bool {
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    !matches!(waitid(WaitId::Pid(pid), options), Ok(None))
}

fn read(pipe: Option<impl Read + Send + 'static>) -> Receiver<Vec<u8>> {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let mut content = Vec::new();
        if let Some(pipe) = pipe {
            let _ = pipe.take(MAX_OUTPUT).read_to_end(&mut content);
        }
        sender.send(content)
    });
    receiver
}

/// The program is gone, so its output is complete, unless it gave the pipe to
/// a process outside its group.
fn collect(output: &Receiver<Vec<u8>>) -> String {
    let content = output.recv_timeout(GRACE).unwrap_or_default();
    String::from_utf8_lossy(&content).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str, input: &str, timeout: u64, stop: bool) -> Finished {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        let timeout = Duration::from_millis(timeout);
        run(&mut command, input, timeout, &AtomicBool::new(stop))
    }

    #[test]
    fn output_and_result_are_returned() {
        let done = shell("cat; echo problem >&2; exit 3", "hello", 5000, false);
        assert_eq!(
            (done.stdout.as_str(), done.stderr.as_str()),
            ("hello", "problem\n")
        );
        assert_eq!(done.end, End::Exited(false));
        assert_eq!(shell("true", "", 5000, false).end, End::Exited(true));
    }

    #[test]
    fn input_that_nobody_reads_is_no_problem() {
        let input = "x".repeat(1024 * 1024);
        assert_eq!(shell("exit 0", &input, 5000, false).end, End::Exited(true));
    }

    #[test]
    fn a_slow_program_and_its_children_are_stopped() {
        for stop in [false, true] {
            let start = Instant::now();
            // The child ignores the friendly request.
            let done = shell("(trap '' TERM; sleep 60) & echo $!; wait", "", 300, stop);
            assert_eq!(done.end, if stop { End::Stopped } else { End::Timeout });
            assert!(start.elapsed() < Duration::from_secs(5));
            if let Ok(child) = done.stdout.trim().parse::<u32>() {
                assert!(is_gone(child), "{child} still runs");
            }
        }
    }

    #[test]
    fn processes_left_behind_are_stopped() {
        let done = shell("sleep 60 >/dev/null 2>&1 & echo $!", "", 5000, false);
        assert_eq!(done.end, End::Exited(true));
        assert!(is_gone(done.stdout.trim().parse().unwrap()));
    }

    #[test]
    fn a_missing_program_is_told_apart() {
        let mut command = Command::new("/does/not/exist");
        let done = run(&mut command, "", POLL, &AtomicBool::new(false));
        assert_eq!(done.end, End::Failed(ErrorKind::NotFound));
    }

    fn is_gone(pid: u32) -> bool {
        // A killed process can stay visible as a zombie for a moment.
        (0..100).any(|_| {
            let state = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            let runs = state
                .rsplit(')')
                .next()
                .is_some_and(|rest| !rest.is_empty() && !rest.trim_start().starts_with(['Z', 'X']));
            if runs {
                thread::sleep(POLL);
            }
            !runs
        })
    }
}
