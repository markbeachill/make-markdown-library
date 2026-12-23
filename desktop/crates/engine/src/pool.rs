//! One converter process, restarted when it crashes or takes too long.

use crate::config::Home;
use crate::proto::{DONE_MARK, Op, Options, Reply, Request};
use crate::{tools, util};
use anyhow::{Context, Result};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// Start afresh now and then, so a leak in a converter cannot build up.
const FILES_PER_PROCESS: u64 = 250;

pub struct Worker {
    program: PathBuf,
    home: PathBuf,
    stop: Arc<AtomicBool>,
    live: Option<Live>,
    next: u64,
}

struct Live {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    used: u64,
}

impl Worker {
    pub fn new(home: &Home, stop: Arc<AtomicBool>) -> Self {
        Self { program: tools::worker_program(), home: home.0.clone(), stop, live: None, next: 0 }
    }

    fn start(&self) -> Result<Live> {
        let mut c = std::process::Command::new(&self.program);
        c.arg("worker").env("MDLIB_HOME", &self.home).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = util::quiet(&mut c)
            .spawn()
            .with_context(|| format!("the converter program {} could not be started", self.program.display()))?;
        let (tx, lines) = channel();
        let out = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line);
                if let Some(id) = line.trim().strip_prefix(DONE_MARK.trim()) {
                    let _ = tx.send(id.trim().to_string());
                }
            }
        });
        Ok(Live { stdin: child.stdin.take().unwrap(), child, lines, used: 0 })
    }

    fn kill(&mut self) {
        if let Some(mut l) = self.live.take() {
            util::kill_tree(&mut l.child);
        }
    }

    /// Ask for one conversion. A crash or timeout comes back as a failed reply;
    /// `Err` means the converter program itself cannot run, or the run was stopped.
    pub fn call(&mut self, op: Op, path: &Path, work_dir: &Path, options: Options) -> Result<Reply> {
        if self.live.as_ref().is_some_and(|l| l.used >= FILES_PER_PROCESS) {
            self.kill();
        }
        if self.live.is_none() {
            self.live = Some(self.start()?);
        }
        self.next += 1;
        std::fs::create_dir_all(work_dir)?;
        let reply_to = work_dir.join(format!("reply-{}.json", self.next));
        // A tool that is a separate program has its own limit, so allow a little longer.
        let limit = Duration::from_secs(options.timeout_secs.max(5) + 10);
        let req = Request { id: self.next, op, path: path.into(), work_dir: work_dir.into(), reply_to: reply_to.clone(), options };
        let fail = |e: &str| Ok(Reply { error: e.into(), ..Default::default() });
        let live = self.live.as_mut().unwrap();
        live.used += 1;
        let line = serde_json::to_string(&req)? + "\n";
        if live.stdin.write_all(line.as_bytes()).and_then(|_| live.stdin.flush()).is_err() {
            self.kill();
            return fail("the converter stopped unexpectedly");
        }
        let started = Instant::now();
        loop {
            match self.live.as_ref().unwrap().lines.recv_timeout(Duration::from_millis(100)) {
                Ok(id) if id == req.id.to_string() => break,
                Ok(_) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    self.kill();
                    return fail("the converter crashed on this file");
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.stop.load(Ordering::Relaxed) {
                self.kill();
                anyhow::bail!("stopped");
            }
            if started.elapsed() > limit {
                self.kill();
                return fail(&format!("took longer than {} seconds, so it was stopped", req.options.timeout_secs));
            }
        }
        let data = std::fs::read(&reply_to).context("the converter gave no answer")?;
        let _ = std::fs::remove_file(&reply_to);
        Ok(serde_json::from_slice(&data)?)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.kill();
    }
}
