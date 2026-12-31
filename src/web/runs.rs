//! Scans that were started in the dashboard. Each one is a program of its own,
//! so that a crash or a stop only ends that scan.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use rustix::process::{Pid, Signal, kill_process};
use serde_json::Value;

use crate::checks::secrets::redact;

/// Finished runs that are remembered.
const KEPT: usize = 50;

#[derive(Default)]
pub struct Runs {
    all: Mutex<BTreeMap<u32, Arc<Run>>>,
}

pub struct Run {
    pub id: u32,
    pub project: PathBuf,
    pub started: Instant,
    pid: Pid,
    progress: Mutex<Progress>,
}

#[derive(Clone, Default)]
pub struct Progress {
    /// `local`, or the kind of the AI check.
    pub step: String,
    pub done: u64,
    pub total: u64,
    pub is_finished: bool,
    /// The number of the saved scan.
    pub scan: Option<i64>,
    pub error: Option<String>,
    is_stopped: bool,
}

pub struct Order {
    pub project: PathBuf,
    /// All changes, and not only what is staged.
    pub working: bool,
    pub local: bool,
}

impl Runs {
    /// Starts a scan, or gives the one that is running in this project.
    pub fn start(&self, order: &Order) -> Result<Arc<Run>> {
        let mut all = self.all.lock().expect("no panic while locked");
        let running = all
            .values()
            .find(|run| run.project == order.project && !run.progress().is_finished);
        if let Some(run) = running {
            return Ok(Arc::clone(run));
        }
        // Works also after the program file was replaced by a newer one.
        let mut child = Command::new("/proc/self/exe")
            .args(["check", "--progress"])
            .arg(if order.working {
                "--working"
            } else {
                "--staged"
            })
            .args(order.local.then_some("--local"))
            .current_dir(&order.project)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("cannot start a scan in {}", order.project.display()))?;
        let id = all.keys().next_back().copied().unwrap_or(0) + 1;
        let run = Arc::new(Run {
            id,
            project: order.project.clone(),
            started: Instant::now(),
            pid: Pid::from_child(&child),
            progress: Mutex::default(),
        });
        let output = child.stdout.take().context("the scan has no output")?;
        let mut errors = child.stderr.take().context("the scan has no output")?;
        let watched = Arc::clone(&run);
        std::thread::spawn(move || {
            let errors = std::thread::spawn(move || {
                let mut text = Vec::new();
                let _ = errors.read_to_end(&mut text);
                String::from_utf8_lossy(&text).trim().to_owned()
            });
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                watched.change(|progress| progress.read(&line));
            }
            let errors = errors.join().unwrap_or_default();
            // Marked as finished before the number of the process can be reused.
            watched.change(|progress| {
                progress.is_finished = true;
                if progress.scan.is_none() {
                    progress.error = Some(if progress.is_stopped {
                        "The scan was stopped.".to_owned()
                    } else if errors.is_empty() {
                        "The scan ended without a result.".to_owned()
                    } else {
                        redact(&errors)
                    });
                }
                let _ = child.wait();
            });
        });
        all.insert(id, Arc::clone(&run));
        while all.len() > KEPT {
            let old = all.values().find(|run| run.progress().is_finished);
            let Some(id) = old.map(|run| run.id) else {
                break;
            };
            all.remove(&id);
        }
        Ok(run)
    }

    pub fn get(&self, id: u32) -> Option<Arc<Run>> {
        let all = self.all.lock().expect("no panic while locked");
        all.get(&id).cloned()
    }

    /// Stops everything, before the dashboard ends. A scan stops its AI
    /// program first, which takes a moment.
    pub fn stop_all(&self) {
        let all = self.all.lock().expect("no panic while locked");
        all.values().for_each(|run| run.stop());
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5)
            && all.values().any(|run| !run.progress().is_finished)
        {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Run {
    pub fn progress(&self) -> Progress {
        self.progress.lock().expect("no panic while locked").clone()
    }

    fn change(&self, change: impl FnOnce(&mut Progress)) {
        change(&mut self.progress.lock().expect("no panic while locked"));
    }

    /// The same as Ctrl+C.
    pub fn stop(&self) {
        let mut progress = self.progress.lock().expect("no panic while locked");
        if !progress.is_finished {
            progress.is_stopped = true;
            let _ = kill_process(self.pid, Signal::INT);
        }
    }
}

impl Progress {
    /// A line from `odwarden check --progress`.
    fn read(&mut self, line: &str) {
        let Ok(line) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if let Some(step) = line["step"].as_str() {
            step.clone_into(&mut self.step);
            self.done = line["done"].as_u64().unwrap_or(0);
            self.total = line["total"].as_u64().unwrap_or(0);
        }
        self.scan = line["scan"].as_i64().or(self.scan);
    }
}
