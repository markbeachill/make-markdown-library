//! Everything the window can ask for. One function, so the desktop app and the
//! interface tests share exactly the same behaviour.

use crate::config::{Home, Job, Settings};
use crate::pool::Worker;
use crate::run::{self, RunOptions};
use crate::state::State;
use crate::watch::Watching;
use crate::{convert, describe, output, quality, schedule, tools, util};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

pub struct Api {
    pub home: Home,
    /// The program Task Scheduler should start.
    pub app_program: String,
    pub watching: Option<Watching>,
}

fn arg<T: serde::de::DeserializeOwned>(args: &Value, name: &str) -> Result<T> {
    serde_json::from_value(args[name].clone()).with_context(|| format!("\"{name}\" is missing or not valid"))
}

impl Api {
    pub fn call(&self, command: &str, args: &Value) -> Result<Value> {
        let id = || arg::<String>(args, "id");
        Ok(match command {
            "app" => {
                let routes = |p| ["pdf", "docx", "doc", "xlsx", "pptx", "html", "msg", "txt", "png"].map(|e| json!({ "type": e, "route": tools::default_route(p, e) }));
                let profiles = ["fast", "balanced", "thorough"].map(|p| json!({ "id": p, "routes": routes(p) }));
                json!({
                    "version": crate::VERSION, "home": self.home.0, "windows": cfg!(windows), "profiles": profiles,
                    "types": crate::config::DEFAULT_TYPES, "picture_types": tools::PICTURES,
                })
            }
            "jobs" => self.jobs()?,
            "job" => serde_json::to_value(self.home.job(&id()?)?)?,
            "new_job" => serde_json::to_value(Job::default())?,
            "save_job" => self.save(arg(args, "job")?)?,
            "delete_job" => {
                let id = id()?;
                if run::is_running(&self.home, &id) {
                    bail!("This job is running. Stop it first.");
                }
                self.home.job(&id)?;
                schedule::remove(&id)?;
                self.home.delete_job(&id)?;
                self.refresh();
                Value::Null
            }
            "preview" => serde_json::to_value(run::preview(&self.home, &arg(args, "job")?)?)?,
            "run" => {
                let id = id()?;
                self.home.job(&id)?.check()?;
                if run::is_running(&self.home, &id) {
                    bail!("This job is already running.");
                }
                let o = RunOptions {
                    trigger: "you".into(),
                    retry_failed: args["retry_failed"].as_bool().unwrap_or(false),
                    everything: args["everything"].as_bool().unwrap_or(false),
                };
                let home = self.home.clone();
                std::thread::spawn(move || run::run(&home, &id, &o));
                Value::Null
            }
            "stop" => {
                State::open(&self.home, &id()?)?.ask_to_stop()?;
                Value::Null
            }
            "status" => self.status(&id()?, 1)?,
            "runs" => self.status(&id()?, 50)?["runs"].clone(),
            "problems" => {
                let s = self.state(&id()?)?;
                let failed = s.files_with(&["failed", "busy"])?;
                let check: Vec<_> = s.files_with(&["ok"])?.into_iter().filter(|f| f.warnings.iter().any(|w| w.starts_with("check this one"))).collect();
                json!({ "failed": failed, "check": check, "zips": s.zip_problems()? })
            }
            "documents" => {
                let s = self.state(&id()?)?;
                let rows = s.files_with(&["ok", "deleted", "outside"])?;
                Value::Array(rows.into_iter().filter(|f| !f.out_hash.is_empty()).map(|f| json!({
                    "rel": f.rel, "out": f.out, "title": f.title, "status": f.status, "words": f.words, "tool": f.tool, "notes": f.warnings.len()
                })).collect())
            }
            "search" => {
                let s = self.state(&id()?)?;
                let known = s.files()?;
                Value::Array(s.search(&arg::<String>(args, "words")?, 200)?.into_iter().filter_map(|(rel, extract)| {
                    let f = known.get(&rel)?;
                    Some(json!({ "rel": rel, "out": f.out, "title": f.title, "extract": extract }))
                }).collect())
            }
            "read" => self.read(&id()?, &arg::<String>(args, "out")?)?,
            "picture" => self.picture(&id()?, &arg::<String>(args, "path")?)?,
            "tools" => json!({ "tools": tools::describe(&self.home.settings()?) }),
            "settings" => serde_json::to_value(self.home.settings()?)?,
            "save_settings" => {
                self.home.save_settings(&arg::<Settings>(args, "settings")?)?;
                Value::Null
            }
            "models" => serde_json::to_value(describe::models(&arg::<String>(args, "address")?)?)?,
            "compare" => self.compare(args)?,
            "place" => {
                // Folders the window may open in Explorer.
                let job = self.home.job(&id()?)?;
                let what: String = arg(args, "what")?;
                let path = match what.as_str() {
                    "output" => PathBuf::from(&job.output),
                    "document" => self.inside(&job, &arg::<String>(args, "out")?)?,
                    "source" => {
                        let rel: String = arg(args, "rel")?;
                        let f = self.state(&job.id)?.files()?.remove(&rel).context("that file is not in this job")?;
                        let shown = match &f.zip {
                            Some(z) => f.shown_as[..f.shown_as.to_lowercase().find(".zip").map(|i| i + 4).unwrap_or(z.len())].to_string(),
                            None => f.shown_as,
                        };
                        PathBuf::from(shown)
                    }
                    _ => bail!("unknown place"),
                };
                if !path.exists() {
                    bail!("{} is not there any more.", path.display());
                }
                json!(path)
            }
            _ => bail!("unknown command {command}"),
        })
    }

    fn refresh(&self) {
        if let Some(w) = &self.watching {
            w.refresh();
        }
    }

    fn state(&self, id: &str) -> Result<State> {
        self.home.job(id)?;
        State::open(&self.home, id)
    }

    fn jobs(&self) -> Result<Value> {
        let mut out = vec![];
        for j in self.home.jobs() {
            match j {
                Ok(job) => {
                    let mut v = self.status(&job.id, 1)?;
                    v["watch_problem"] = json!(self.watching.as_ref().and_then(|w| w.problems.lock().unwrap().get(&job.id).cloned()));
                    v["job"] = serde_json::to_value(job)?;
                    out.push(v);
                }
                Err(e) => out.push(json!({ "error": format!("{e:#}") })),
            }
        }
        Ok(Value::Array(out))
    }

    fn status(&self, id: &str, runs: usize) -> Result<Value> {
        let s = self.state(id)?;
        let running = run::is_running(&self.home, id);
        let mut list = s.runs(runs)?;
        for r in list.iter_mut().filter(|r| r.state == "running" && !running) {
            r.state = "interrupted".into();
            r.message = "The app or PC stopped during this run. The next run carries on.".into();
        }
        Ok(json!({ "running": running, "runs": list, "counts": s.counts()? }))
    }

    fn save(&self, job: Job) -> Result<Value> {
        let before = if job.id.is_empty() { None } else { Some(self.home.job(&job.id)?) };
        if let Some(b) = &before
            && b.output != job.output.trim()
            && run::is_running(&self.home, &b.id)
        {
            bail!("This job is running. Stop it before changing its output folder.");
        }
        let job = self.home.save_job(job)?;
        self.refresh();
        // The job is safe either way, so report a schedule problem separately.
        let problem = schedule::apply(&job, &self.app_program).err().map(|e| format!("{e:#}"));
        Ok(json!({ "job": job, "schedule_problem": problem }))
    }

    /// A path inside the job's output folder, and nowhere else.
    fn inside(&self, job: &Job, rel: &str) -> Result<PathBuf> {
        if rel.split(['/', '\\']).any(|p| p.is_empty() || p == ".." || p == "." || p.contains(':')) {
            bail!("that path is not valid");
        }
        Ok(util::join_rel(Path::new(&job.output), rel))
    }

    fn read(&self, id: &str, out: &str) -> Result<Value> {
        let job = self.home.job(id)?;
        let path = self.inside(&job, out)?;
        let text = std::fs::read_to_string(&path).with_context(|| format!("{} could not be opened", path.display()))?;
        let (head, body) = output::split(&text);
        let row = self.state(id)?.file_by_out(out)?;
        Ok(json!({ "details": head, "text": body, "file": row }))
    }

    fn picture(&self, id: &str, rel: &str) -> Result<Value> {
        use base64::Engine;
        let path = self.inside(&self.home.job(id)?, rel)?;
        let kind = match util::ext_of(rel).as_str() {
            "png" => "png", "jpg" | "jpeg" => "jpeg", "gif" => "gif", "webp" => "webp", "bmp" => "bmp",
            _ => bail!("this kind of picture cannot be shown here"),
        };
        let data = std::fs::read(path)?;
        if data.len() > 30_000_000 {
            bail!("the picture is too large to show");
        }
        Ok(json!(format!("data:image/{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(data))))
    }

    /// Convert one file with several tools, for the side-by-side screen.
    fn compare(&self, args: &Value) -> Result<Value> {
        let path = PathBuf::from(arg::<String>(args, "path")?);
        let list: Vec<String> = arg(args, "tools")?;
        let job: Job = serde_json::from_value(args["job"].clone()).unwrap_or_default();
        if !path.is_file() {
            bail!("Choose a file to compare.");
        }
        let ext = util::ext_of(&path.to_string_lossy());
        let found = tools::find(&self.home.settings()?);
        let scratch = tempfile::tempdir()?;
        let mut options = job.options(4);
        options.want_pictures = false;
        let mut worker = Worker::new(&self.home, Arc::default());
        let mut results = vec![];
        for tool in list.iter().take(4) {
            let started = Instant::now();
            let r = convert::try_tool(tool, &path, &found, &mut worker, scratch.path(), &options)?;
            let ms = started.elapsed().as_millis() as u64;
            let q = quality::judge(&r, &ext, job.convert.min_chars);
            results.push(json!({
                "tool": tool, "ms": ms, "error": r.error, "words": q.words, "problem": if r.ok { q.problem } else { String::new() },
                "text": util::clip(&r.text, 400_000), "notes": r.warnings,
            }));
        }
        Ok(Value::Array(results))
    }
}
