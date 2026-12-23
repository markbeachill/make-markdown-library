//! Running jobs shortly after files change, while the app is open.

use crate::config::{Home, Job};
use crate::run::{self, RunOptions};
use crate::util;
use notify::{RecursiveMode, Watcher};
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Wait for things to go quiet, so a big copy is one run rather than many.
const QUIET: Duration = Duration::from_secs(10);
/// Change notices can be missed, so check everything now and then as well.
const FULL_CHECK: Duration = Duration::from_secs(6 * 3600);

struct Watched {
    job: Job,
    _watcher: Option<notify::RecommendedWatcher>,
    events: Receiver<()>,
    last: Option<Instant>,
    checked: Instant,
}

#[derive(Clone)]
pub struct Watching {
    wake: Sender<()>,
    pub problems: Arc<Mutex<HashMap<String, String>>>,
}

impl Watching {
    /// Look at the job list again, after a job has been saved or deleted.
    pub fn refresh(&self) {
        let _ = self.wake.send(());
    }
}

fn watch(job: Job, problems: &Mutex<HashMap<String, String>>) -> Watched {
    let (tx, events) = channel();
    let output = job.output.clone();
    let made = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
        let relevant = match e {
            Ok(e) => !e.kind.is_access() && (e.paths.is_empty() || e.paths.iter().any(|p| !util::same_or_inside(p, Path::new(&output)))),
            Err(_) => true,
        };
        if relevant {
            let _ = tx.send(());
        }
    })
    .and_then(|mut w| {
        for s in &job.sources {
            w.watch(Path::new(&s.path), RecursiveMode::Recursive)?;
        }
        Ok(w)
    });
    let mut p = problems.lock().unwrap();
    match &made {
        Ok(_) => p.remove(&job.id),
        Err(e) => p.insert(job.id.clone(), format!("Changes are only checked every 6 hours, because this folder cannot be watched: {e}")),
    };
    Watched { job, _watcher: made.ok(), events, last: None, checked: Instant::now() }
}

pub fn start(home: Home) -> Watching {
    let (wake, woken) = channel::<()>();
    let handle = Watching { wake: wake.clone(), problems: Default::default() };
    let problems = handle.problems.clone();
    let _ = wake.send(());
    std::thread::spawn(move || {
        let mut all: HashMap<String, Watched> = HashMap::new();
        loop {
            if woken.recv_timeout(Duration::from_secs(1)).is_ok() {
                let jobs: Vec<Job> = home.jobs().into_iter().flatten().filter(|j| j.schedule.watch).collect();
                all.retain(|id, w| jobs.iter().any(|j| j.id == *id && *j == w.job));
                for j in jobs {
                    if !all.contains_key(&j.id) {
                        all.insert(j.id.clone(), watch(j, &problems));
                    }
                }
            }
            for (id, w) in &mut all {
                if w.events.try_iter().count() > 0 {
                    w.last = Some(Instant::now());
                }
                let due = w.last.is_some_and(|t| t.elapsed() > QUIET) || w.checked.elapsed() > FULL_CHECK;
                if due && !run::is_running(&home, id) {
                    w.last = None;
                    w.checked = Instant::now();
                    let (home, id) = (home.clone(), id.clone());
                    std::thread::spawn(move || run::run(&home, &id, &RunOptions { trigger: "watch".into(), ..Default::default() }));
                }
            }
        }
    });
    handle
}
