//! Running a job from start to finish.

use crate::config::{Home, Job};
use crate::convert::{self, Converted};
use crate::output::{self, Writer};
use crate::pool::Worker;
use crate::scan::{self, Entry, Scan};
use crate::state::{FileRow, PictureRow, RunRow, State};
use crate::tools::{self, Found};
use crate::{describe, library, pictures, util};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    /// `you`, `schedule`, `watch` or `command line`.
    pub trigger: String,
    /// Try failed files again even though they have not changed.
    pub retry_failed: bool,
    /// Convert everything again.
    pub everything: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    New,
    Changed,
    NewSettings,
    Missing,
    Retry,
    Forced,
}

struct Todo {
    entry: Entry,
    out: String,
    settings: String,
    route: tools::Route,
    prev: Option<FileRow>,
    why: Why,
}

/// Only one run of a job at a time, across the app, schedules and command line.
struct Lock(#[allow(dead_code)] std::fs::File);

fn lock(home: &Home, id: &str) -> Result<Option<Lock>> {
    let path = home.lock_file(id);
    std::fs::create_dir_all(path.parent().unwrap())?;
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
    match f.try_lock() {
        Ok(()) => Ok(Some(Lock(f))),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

pub fn is_running(home: &Home, id: &str) -> bool {
    matches!(lock(home, id), Ok(None))
}

fn setup(home: &Home, job: &Job) -> Result<Found> {
    job.check()?;
    Ok(tools::find(&home.settings()?))
}

/// Decide whether a file needs converting. `None` means it is up to date.
fn decide(prev: Option<&FileRow>, e: &Entry, settings: &str, out: &str, root: &Path, job: &Job, o: &RunOptions) -> Option<Why> {
    let Some(p) = prev else { return Some(Why::New) };
    if p.status == "deleted" || p.status == "outside" && p.out_hash.is_empty() {
        return Some(Why::New);
    }
    if o.everything {
        return Some(Why::Forced);
    }
    if p.size != e.size || p.mtime != e.mtime {
        return Some(Why::Changed);
    }
    match p.status.as_str() {
        "busy" => return Some(Why::Retry),
        "failed" => return (o.retry_failed || p.settings != settings).then_some(Why::Retry),
        _ => {}
    }
    if !util::join_rel(root, &p.out).is_file() {
        return Some(Why::Missing);
    }
    if (p.settings != settings && job.keep.redo_on_new_settings) || p.out != out {
        return Some(Why::NewSettings);
    }
    None
}

struct Planned {
    todo: Vec<Todo>,
    /// Every file that exists now.
    seen: HashSet<String>,
    unchanged: Vec<String>,
    in_use: HashSet<String>,
}

fn plan(job: &Job, found: &Found, files: Vec<Entry>, kept: &[String], known: &HashMap<String, FileRow>, reserved: &HashSet<String>, o: &RunOptions) -> Planned {
    let root = PathBuf::from(&job.output);
    let names = output::plan_names(
        files.iter().map(|f| f.rel.as_str()).chain(kept.iter().map(String::as_str)),
        job.extras.names == "short",
        job.extras.short_paths.then(|| output::path_limit(&root)),
        reserved,
    );
    let mut settings: HashMap<String, String> = HashMap::new();
    let mut p = Planned { todo: vec![], seen: kept.iter().cloned().collect(), unchanged: kept.to_vec(), in_use: names.values().map(|n| n.to_lowercase()).collect() };
    for entry in files {
        let route = tools::route(&job.convert, &entry.rel, &entry.ext);
        let hash = settings
            .entry(format!("{}|{route:?}", entry.ext))
            .or_insert_with(|| {
                let commands: Vec<_> = route
                    .tools
                    .iter()
                    .filter(|t| !tools::is_built_in(t))
                    .map(|t| found.command(t).ok().flatten())
                    .collect();
                job.settings_hash(&entry.ext, &route, &commands)
            })
            .clone();
        let out = names[&entry.rel].clone();
        let prev = known.get(&entry.rel).cloned();
        p.seen.insert(entry.rel.clone());
        match decide(prev.as_ref(), &entry, &hash, &out, &root, job, o) {
            Some(why) => p.todo.push(Todo { entry, out, settings: hash, route, prev, why }),
            None => p.unchanged.push(entry.rel),
        }
    }
    p
}

/// Names of documents whose source is not there now. They may be kept, so no
/// other file may take them.
fn reserved(files: &[Entry], kept: &[String], known: &HashMap<String, FileRow>) -> HashSet<String> {
    let here: HashSet<&str> = files.iter().map(|f| f.rel.as_str()).chain(kept.iter().map(String::as_str)).collect();
    known.values().filter(|r| !r.out_hash.is_empty() && !here.contains(r.rel.as_str())).map(|r| r.out.to_lowercase()).collect()
}

/// The settings that decide which files are taken from a ZIP.
fn zip_choice(job: &Job) -> String {
    util::sha256(serde_json::to_string(&job.files).unwrap_or_default().as_bytes())[..16].to_string()
}

/// Whether a ZIP has to be opened, or its files are all known to be up to date.
fn zip_is_current(job: &Job, found: &Found, state: &State, z: &Entry, known: &HashMap<String, FileRow>, o: &RunOptions) -> Result<Option<Vec<String>>> {
    if state.zip(&z.rel)? != Some((z.size, z.mtime, zip_choice(job))) {
        return Ok(None);
    }
    let children: Vec<&FileRow> = known.values().filter(|f| f.zip.as_deref() == Some(&z.rel) && f.status != "deleted").collect();
    let entries: Vec<Entry> = children
        .iter()
        .map(|f| Entry {
            rel: f.rel.clone(), path: PathBuf::new(), shown_as: f.shown_as.clone(), size: f.size, mtime: f.mtime,
            ext: f.ext.clone(), zip: f.zip.clone(),
        })
        .collect();
    let p = plan(job, found, entries, &[], known, &HashSet::new(), o);
    // Names depend on every file, so they are checked in the main plan.
    Ok(p.todo.iter().all(|t| t.why == Why::NewSettings && t.prev.as_ref().is_some_and(|x| x.settings == t.settings)).then(|| p.seen.into_iter().collect()))
}

#[derive(Debug, Default, Serialize)]
pub struct Preview {
    pub by_type: BTreeMap<String, u64>,
    pub reasons: BTreeMap<String, u64>,
    pub to_convert: u64,
    pub unchanged: u64,
    pub zips_to_open: u64,
    pub sample: Vec<serde_json::Value>,
    pub left_out: Vec<(String, String)>,
    pub left_out_total: u64,
    pub unreadable: Vec<(String, String)>,
    pub missing_tools: Vec<String>,
}

/// What a run would do, without converting or writing anything.
pub fn preview(home: &Home, job: &Job) -> Result<Preview> {
    let mut job = job.clone();
    job.tidy();
    let found = setup(home, &job)?;
    let scan = scan::scan(&job)?;
    let state = if job.id.is_empty() || !home.state_file(&job.id).exists() { None } else { Some(State::open(home, &job.id)?) };
    let known = state.as_ref().map(|s| s.files()).transpose()?.unwrap_or_default();
    let o = RunOptions::default();
    let mut out = Preview::default();
    let mut kept = vec![];
    for z in &scan.zips {
        match state.as_ref().map(|s| zip_is_current(&job, &found, s, z, &known, &o)).transpose()?.flatten() {
            Some(rels) => kept.extend(rels),
            None => out.zips_to_open += 1,
        }
    }
    let taken = reserved(&scan.files, &kept, &known);
    let p = plan(&job, &found, scan.files, &kept, &known, &taken, &o);
    out.unchanged = p.unchanged.len() as u64;
    out.to_convert = p.todo.len() as u64;
    let mut missing = std::collections::BTreeSet::new();
    for t in &p.todo {
        *out.by_type.entry(t.entry.ext.clone()).or_default() += 1;
        *out.reasons.entry(serde_json::to_value(t.why)?.as_str().unwrap_or("").into()).or_default() += 1;
        if out.sample.len() < 300 {
            out.sample.push(serde_json::json!({ "rel": t.entry.rel, "out": t.out, "why": t.why, "tools": t.route.tools, "best": t.route.best }));
        }
    }
    for r in &job.convert.rules {
        for t in &r.tools {
            if found.command(t).is_err() {
                missing.insert(t.clone());
            }
        }
    }
    out.missing_tools = missing.into_iter().collect();
    out.left_out_total = scan.left_out.len() as u64;
    out.left_out = scan.left_out.into_iter().take(200).collect();
    out.unreadable = scan.unreadable;
    Ok(out)
}

enum Done {
    File { row: Box<FileRow>, pictures: Option<Vec<PictureRow>>, text: Option<String>, unchanged: bool },
    Fatal(String),
    Finished,
}

fn processors() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4)
}

/// Run a job. Returns the final record, or `None` if it was already running.
pub fn run(home: &Home, id: &str, o: &RunOptions) -> Result<Option<RunRow>> {
    let Some(_lock) = lock(home, id)? else { return Ok(None) };
    let state = State::open(home, id)?;
    let mut run = RunRow { id: state.start_run(&o.trigger)?, trigger: o.trigger.clone(), started: util::now(), state: "running".into(), ..Default::default() };
    let stop = Arc::new(AtomicBool::new(false));
    let result = home.job(id).and_then(|job| run_inner(home, &job, &state, o, &mut run, &stop));
    run.finished = util::now();
    run.current.clear();
    run.phase.clear();
    match result {
        Ok(()) if stop.load(Ordering::Relaxed) => {
            run.state = "cancelled".into();
            run.message = "Stopped before the end. The next run carries on from here.".into();
        }
        Ok(()) => run.state = "done".into(),
        Err(e) => {
            run.state = "failed".into();
            run.message = format!("{e:#}");
        }
    }
    state.save_run(&run)?;
    Ok(Some(run))
}

fn run_inner(home: &Home, job: &Job, state: &State, o: &RunOptions, run: &mut RunRow, stop: &Arc<AtomicBool>) -> Result<()> {
    let found = setup(home, job)?;
    let settings = home.settings()?;
    let mut notes: Vec<String> = vec![];
    run.phase = "Looking for files".into();
    let update = |run: &RunRow| -> Result<bool> {
        if state.save_run(run)? {
            stop.store(true, Ordering::Relaxed);
        }
        Ok(stop.load(Ordering::Relaxed))
    };
    update(run)?;
    let Scan { files: mut entries, zips, mut unreadable, left_out } = scan::scan(job)?;
    if unreadable.len() >= job.sources.len() && entries.is_empty() && zips.is_empty() {
        bail!("{}", unreadable.first().map(|u| u.1.clone()).unwrap_or_default());
    }
    if let Some(u) = unreadable.first() {
        notes.push(format!("{} folder(s) could not be read, so their markdown was left as it was: {}", unreadable.len(), u.1));
    }
    std::fs::create_dir_all(&job.output).with_context(|| format!("the output folder {} could not be made", job.output))?;
    let known = state.files()?;
    // Only this run can be using the job's work folder, so anything there was
    // left by a run that was cut short.
    let work = home.0.join("work");
    std::fs::create_dir_all(&work)?;
    let _ = std::fs::remove_dir_all(work.join(&job.id));
    let scratch = tempfile::Builder::new().rand_bytes(0).prefix(&job.id).tempdir_in(&work).context("no space for temporary files")?;

    run.phase = "Opening ZIP files".into();
    let mut kept = vec![];
    let mut opened = HashSet::new();
    let all_zips: HashSet<String> = zips.iter().map(|z| z.rel.clone()).collect();
    let mut zip_records = vec![];
    for (i, z) in zips.iter().enumerate() {
        if let Some(rels) = zip_is_current(job, &found, state, z, &known, o)? {
            kept.extend(rels);
            continue;
        }
        run.current = z.rel.clone();
        if update(run)? {
            return Ok(());
        }
        let dir = scratch.path().join(format!("zip-{i}"));
        std::fs::create_dir_all(&dir)?;
        match scan::unpack(z, &job.files, &dir) {
            Ok(u) => {
                entries.extend(u.files);
                opened.insert(z.rel.clone());
                zip_records.push((z, u.problems));
            }
            Err(e) => {
                // Treat what was in it before as still there.
                unreadable.push((z.rel.clone(), String::new()));
                zip_records.push((z, vec![format!("{e:#}")]));
            }
        }
    }

    run.phase = "Checking for changes".into();
    let taken = reserved(&entries, &kept, &known);
    let planned = plan(job, &found, entries, &kept, &known, &taken, o);
    run.unchanged = planned.unchanged.len() as u64;
    run.total = planned.todo.len() as u64;
    // A file that was left out before may simply be back.
    for rel in &planned.unchanged {
        if let Some(r) = known.get(rel).filter(|r| r.status == "outside") {
            state.put_file(&FileRow { status: "ok".into(), ..r.clone() })?;
        }
    }
    let writer = Writer::new(job, planned.in_use);
    if !convert_all(home, job, state, &found, &writer, settings.parallel, planned.todo, scratch.path(), run, stop)? {
        return Ok(());
    }
    // ZIPs count as done only once everything inside them has been handled.
    for (z, problems) in &zip_records {
        state.put_zip(&z.rel, z.size, z.mtime, &zip_choice(job), problems)?;
    }

    run.phase = "Checking for deleted files".into();
    update(run)?;
    let left: HashSet<&str> = left_out.iter().map(|l| l.0.as_str()).collect();
    let cannot_tell = |rel: &str| {
        left.contains(rel) || unreadable.iter().any(|(u, _)| rel == u || rel.strip_prefix(u.as_str()).is_some_and(|r| r.starts_with('/')))
    };
    let labels: HashSet<&str> = job.sources.iter().map(|s| s.label.as_str()).collect();
    let mut gone = vec![];
    for r in known.values() {
        if r.status == "deleted" || planned.seen.contains(&r.rel) || cannot_tell(&r.rel) {
            continue;
        }
        let still_there = match &r.zip {
            None => Path::new(&r.shown_as).exists(),
            Some(z) => all_zips.contains(z) && !opened.contains(z) || (!job.files.open_zips && !cannot_tell(z)),
        };
        // No longer part of the job, but not deleted either.
        if still_there || !labels.contains(r.rel.split('/').next().unwrap_or("")) || (r.zip.is_some() && !job.files.types.contains(&r.ext)) {
            if r.status == "ok" {
                state.put_file(&FileRow { status: "outside".into(), ..r.clone() })?;
            }
            continue;
        }
        gone.push(r.clone());
    }
    let mut when_deleted = job.keep.when_deleted.as_str();
    let total_known = known.values().filter(|r| r.status == "ok").count();
    if when_deleted == "remove" && gone.len() >= 10 && gone.len() * 2 > total_known {
        when_deleted = "keep";
        notes.push(format!("{} files disappeared at once, so their markdown was kept in case that was a mistake", gone.len()));
    }
    let now = util::now();
    for r in &gone {
        if r.out_hash.is_empty() {
            state.forget(&r.rel)?;
            continue;
        }
        match when_deleted {
            "remove" => {
                writer.remove(&r.out, &r.out_hash)?;
                state.forget(&r.rel)?;
            }
            "history" => {
                writer.to_history(&r.out)?;
                state.forget(&r.rel)?;
            }
            _ => {
                let hash = writer.mark_deleted(&r.out, &now)?;
                state.put_file(&FileRow {
                    status: "deleted".into(), deleted_at: now.clone(), out_hash: hash.unwrap_or(r.out_hash.clone()), ..r.clone()
                })?;
            }
        }
        run.deleted += 1;
    }
    for z in state.0.prepare("SELECT rel FROM zips")?.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()? {
        if !all_zips.contains(&z) && !cannot_tell(&z) {
            state.forget_zip(&z)?;
        }
    }

    if job.pictures.describe.enabled {
        run.phase = "Describing pictures".into();
        if let Err(e) = describe_pictures(job, state, &writer, run, &update) {
            notes.push(format!("Pictures were not described: {e:#}"));
        }
        if update(run)? {
            return Ok(());
        }
    }
    run.phase = "Writing the index".into();
    update(run)?;
    if job.extras.index {
        library::write_index(job, state)?;
    }
    if job.extras.combined {
        library::write_combined(job, state)?;
    }
    if !left_out.is_empty() {
        notes.push(format!("{} file(s) were left out: {}", left_out.len(), left_out[0].1));
    }
    run.message = notes.join(". ");
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn convert_all(
    home: &Home, job: &Job, state: &State, found: &Found, writer: &Writer, parallel: usize, todo: Vec<Todo>, scratch: &Path,
    run: &mut RunRow, stop: &Arc<AtomicBool>,
) -> Result<bool> {
    run.phase = "Converting".into();
    // Files that could be identical stay together, so each is converted once.
    let mut groups: BTreeMap<(String, u64, String), Vec<Todo>> = BTreeMap::new();
    for t in todo {
        groups.entry((t.entry.ext.clone(), t.entry.size, format!("{}{:?}", t.settings, t.route))).or_default().push(t);
    }
    let mut groups: Vec<Vec<Todo>> = groups.into_values().collect();
    // Largest first, so one big file does not hold up the end.
    groups.sort_by_key(|g| std::cmp::Reverse(g[0].entry.size));
    let cores = processors();
    let workers = if parallel > 0 { parallel.min(64) } else { cores.div_ceil(2).clamp(1, 8) }.min(groups.len().max(1));
    let threads = (cores / workers).max(1);
    let queue = Mutex::new(VecDeque::from(groups));
    let busy: Mutex<BTreeMap<usize, String>> = Mutex::new(BTreeMap::new());
    let (tx, rx) = channel();
    std::thread::scope(|scope| -> Result<bool> {
        for w in 0..workers {
            let (tx, queue, busy) = (tx.clone(), &queue, &busy);
            scope.spawn(move || {
                let mut worker = Worker::new(home, stop.clone());
                let mut n = 0;
                loop {
                    let Some(group) = queue.lock().unwrap().pop_front() else { break };
                    let mut done: HashMap<String, Converted> = HashMap::new();
                    for t in group {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        n += 1;
                        busy.lock().unwrap().insert(w, t.entry.rel.clone());
                        let dir = scratch.join(format!("w{w}-{n}"));
                        let result = one(job, found, writer, &mut worker, &t, &dir, threads, &mut done);
                        // Pictures of a file that may have a twin are kept until its group is done.
                        if done.is_empty() {
                            let _ = std::fs::remove_dir_all(&dir);
                        }
                        let message = match result {
                            Ok(d) => d,
                            Err(_) if stop.load(Ordering::Relaxed) => break,
                            Err(e) => Done::Fatal(format!("{e:#}")),
                        };
                        let fatal = matches!(message, Done::Fatal(_));
                        let _ = tx.send(message);
                        if fatal {
                            stop.store(true, Ordering::Relaxed);
                        }
                    }
                    for i in 0..=n {
                        let _ = std::fs::remove_dir_all(scratch.join(format!("w{w}-{i}")));
                    }
                    busy.lock().unwrap().remove(&w);
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                }
                let _ = tx.send(Done::Finished);
            });
        }
        let mut open = workers;
        let mut fatal = None;
        let mut saved = Instant::now();
        while open > 0 {
            match rx.recv_timeout(Duration::from_millis(300)) {
                Ok(Done::Finished) => open -= 1,
                Ok(Done::Fatal(e)) => fatal = Some(e),
                Ok(Done::File { row, pictures, text, unchanged }) => {
                    let save = || -> Result<()> {
                        let tx = state.0.unchecked_transaction()?;
                        state.put_file(&row)?;
                        if let Some(p) = &pictures {
                            state.put_pictures(&row.rel, p)?;
                        }
                        if let Some(t) = &text {
                            state.set_search(&row.rel, job.extras.search.then_some((&row.title, t)))?;
                        }
                        Ok(tx.commit()?)
                    };
                    if let Err(e) = save() {
                        stop.store(true, Ordering::Relaxed);
                        fatal = Some(format!("the job's records could not be saved: {e:#}"));
                    }
                    run.done += 1;
                    match row.status.as_str() {
                        "ok" if unchanged => run.unchanged += 1,
                        "ok" => run.converted += 1,
                        _ => run.failed += 1,
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if saved.elapsed() > Duration::from_millis(400) {
                saved = Instant::now();
                run.current = busy.lock().unwrap().values().cloned().collect::<Vec<_>>().join("\n");
                if state.save_run(run)? {
                    stop.store(true, Ordering::Relaxed);
                }
            }
        }
        run.current.clear();
        match fatal {
            Some(e) => bail!("{e}"),
            None => Ok(!stop.load(Ordering::Relaxed)),
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn one(job: &Job, found: &Found, writer: &Writer, worker: &mut Worker, t: &Todo, dir: &Path, threads: usize, done: &mut HashMap<String, Converted>) -> Result<Done> {
    let started = Instant::now();
    let e = &t.entry;
    let mut row = FileRow {
        rel: e.rel.clone(), zip: e.zip.clone(), shown_as: e.shown_as.clone(), ext: e.ext.clone(), size: e.size, mtime: e.mtime,
        out: t.out.clone(), settings: t.settings.clone(), ..Default::default()
    };
    // Earlier markdown stays in place when a new conversion fails.
    let failed = |mut row: FileRow, status: &str, error: String, tool: String| {
        if let Some(p) = &t.prev {
            row.out = p.out.clone();
            row.out_hash = p.out_hash.clone();
            row.converted_at = p.converted_at.clone();
            row.title = p.title.clone();
        }
        row.status = status.into();
        row.error = error;
        row.tool = tool;
        Done::File { row: Box::new(row), pictures: None, text: None, unchanged: false }
    };
    row.hash = match util::sha256_file(&e.path) {
        Ok(h) => h,
        Err(x) => {
            let in_use = x.downcast_ref::<std::io::Error>().and_then(|i| i.raw_os_error()).is_some_and(|c| cfg!(windows) && (c == 32 || c == 33));
            let text = if in_use { "open in another program. It will be tried again on the next run".into() } else { format!("could not be opened: {x}") };
            return Ok(failed(row, "busy", text, String::new()));
        }
    };
    // Saved again with the same contents: nothing to do but note the new date.
    if let Some(p) = &t.prev
        && t.why == Why::Changed && p.status == "ok" && p.hash == row.hash && p.settings == t.settings && p.out == t.out
        && writer.path(&p.out).is_file()
    {
        let row = FileRow { size: e.size, mtime: e.mtime, shown_as: e.shown_as.clone(), ..p.clone() };
        return Ok(Done::File { row: Box::new(row), pictures: None, text: None, unchanged: true });
    }
    let mut c = match done.get(&row.hash) {
        Some(c) => c.clone(),
        None => {
            let c = convert::convert(job, &e.path, &e.ext, &t.route, found, worker, dir, threads)?;
            done.insert(row.hash.clone(), c.clone());
            c
        }
    };
    row.attempts = c.attempts.clone();
    row.ms = started.elapsed().as_millis() as u64;
    if !c.error.is_empty() {
        return Ok(failed(row, "failed", c.error, c.tool));
    }
    match writer.write(e, &row.hash, &t.out, t.prev.as_ref(), &mut c) {
        Ok(h) => row.out_hash = h,
        Err(x) => {
            if std::fs::create_dir_all(&writer.root).is_err() {
                return Err(x.context("the output folder is no longer available"));
            }
            return Ok(failed(row, "busy", format!("the markdown could not be written: {x:#}"), c.tool));
        }
    }
    row.status = "ok".into();
    row.tool = c.tool;
    row.tool_version = c.tool_version;
    row.warnings = c.warnings;
    row.words = c.words;
    row.pages = c.pages;
    row.pictures = c.pictures.len() as u64;
    row.title = c.title;
    row.converted_at = util::now();
    Ok(Done::File { row: Box::new(row), pictures: Some(c.pictures), text: Some(c.text), unchanged: false })
}

/// Add AI descriptions to pictures that have none. Documents are not converted again.
fn describe_pictures(job: &Job, state: &State, writer: &Writer, run: &mut RunRow, update: &dyn Fn(&RunRow) -> Result<bool>) -> Result<()> {
    let c = &job.pictures.describe;
    let mut left = if c.max_per_run == 0 { usize::MAX } else { c.max_per_run };
    let mut failures = 0;
    let asked = util::sha256(format!("{}\0{}", c.model, c.prompt).as_bytes());
    for f in state.files_with(&["ok"])? {
        let mut pics = state.pictures(&f.rel)?;
        if left == 0 || pics.iter().all(|p| !p.description.is_empty() || p.file.is_empty()) {
            continue;
        }
        run.current = f.rel.clone();
        let folder = writer.path(&output::picture_folder(&f.out));
        let mut new = vec![];
        for p in pics.iter_mut().filter(|p| p.description.is_empty() && !p.file.is_empty()) {
            if left == 0 || update(run)? {
                break;
            }
            let text = match state.known_description(&p.id, &asked)? {
                Some(t) => t,
                None => {
                    left -= 1;
                    match describe::describe(c, &folder.join(&p.file)) {
                        Ok(t) => {
                            state.remember_description(&p.id, &asked, &t)?;
                            t
                        }
                        Err(e) => {
                            failures += 1;
                            if failures >= 3 {
                                bail!(e);
                            }
                            continue;
                        }
                    }
                }
            };
            p.description = text;
            new.push(p.clone());
        }
        if new.is_empty() {
            continue;
        }
        let path = writer.path(&f.out);
        let Ok(old) = std::fs::read_to_string(&path) else { continue };
        let own = util::sha256(old.as_bytes()) == f.out_hash;
        let text = new.iter().fold(old, |t, p| pictures::insert_description(&t, &p.id, p.n, &p.description));
        util::write_atomic(&path, text.as_bytes())?;
        state.put_pictures(&f.rel, &pics)?;
        state.set_search(&f.rel, job.extras.search.then_some((&f.title, output::split(&text).1)))?;
        // A file edited by hand keeps its old fingerprint, so the edit is still noticed.
        if own {
            state.put_file(&FileRow { out_hash: util::sha256(text.as_bytes()), ..f })?;
        }
    }
    Ok(())
}
