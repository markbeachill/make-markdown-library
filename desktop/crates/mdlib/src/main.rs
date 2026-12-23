//! `mdlib`: the command line, and the worker the app uses for converting.

mod external;
mod ocr;
mod repair;
#[cfg(feature = "dev-server")]
mod serve;
mod text;
mod worker;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use mdlib_engine::api::Api;
use mdlib_engine::config::{Home, Job};
use mdlib_engine::run::{self, RunOptions};
use mdlib_engine::state::State;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "mdlib", version, about = "Keep folders of markdown up to date with your documents")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List your jobs
    Jobs,
    /// Create a job, or replace one, from a settings file
    Import { file: PathBuf },
    /// Print a job's settings
    Show { job: String },
    /// Show what a run would do, without doing it
    Preview { job: String },
    /// Run a job
    Run {
        job: String,
        /// Try files that failed before
        #[arg(long)]
        retry_failed: bool,
        /// Convert everything again
        #[arg(long)]
        everything: bool,
    },
    /// List files that could not be converted
    Problems { job: String },
    /// Show which converters are ready
    Tools,
    /// Convert files for the app (internal)
    #[command(hide = true)]
    Worker,
    /// Serve the window to a browser, for interface tests
    #[cfg(feature = "dev-server")]
    Serve { ui: PathBuf, port: u16 },
}

fn main() {
    let result = match Cli::parse().command {
        Cmd::Worker => worker::serve().map(|_| 0),
        other => command(other),
    };
    match result {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
    }
}

fn command(cmd: Cmd) -> Result<i32> {
    let home = Home::default_location()?;
    match cmd {
        Cmd::Jobs => {
            for j in home.jobs() {
                match j {
                    Ok(j) => println!("{}\t{}\t{}", j.id, j.name, j.output),
                    Err(e) => eprintln!("{e:#}"),
                }
            }
        }
        Cmd::Import { file } => {
            let job: Job = toml::from_str(&std::fs::read_to_string(file)?)?;
            println!("{}", home.save_job(job)?.id);
        }
        Cmd::Show { job } => print!("{}", toml::to_string_pretty(&home.job(&job)?)?),
        Cmd::Preview { job } => println!("{}", serde_json::to_string_pretty(&run::preview(&home, &home.job(&job)?)?)?),
        Cmd::Run { job, retry_failed, everything } => {
            home.job(&job)?;
            let o = RunOptions { trigger: "command line".into(), retry_failed, everything };
            let Some(r) = run::run(&home, &job, &o)? else { bail!("this job is already running") };
            println!(
                "{}: {} converted, {} unchanged, {} failed, {} sources deleted",
                r.state, r.converted, r.unchanged, r.failed, r.deleted
            );
            let waiting = State::open(&home, &job)?.files_with(&["failed", "busy"])?.len();
            if waiting > 0 {
                println!("{waiting} file(s) are not converted. To see why: mdlib problems {job}");
            }
            if !r.message.is_empty() {
                println!("{}", r.message);
            }
            return Ok(if r.state != "done" { 1 } else if r.failed > 0 { 2 } else { 0 });
        }
        Cmd::Problems { job } => {
            home.job(&job)?;
            for f in State::open(&home, &job)?.files_with(&["failed", "busy"])? {
                println!("{}\t{}", f.rel, f.error);
            }
        }
        Cmd::Tools => {
            let api = Api { home, app_program: String::new(), watching: None };
            for t in api.call("tools", &serde_json::Value::Null)?["tools"].as_array().into_iter().flatten() {
                println!("{}\t{}", t["id"].as_str().unwrap_or(""), if t["ready"] == true { "ready" } else { "not installed" });
            }
        }
        #[cfg(feature = "dev-server")]
        Cmd::Serve { ui, port } => serve::serve(home, &ui, port)?,
        Cmd::Worker => unreachable!(),
    }
    Ok(0)
}
