//! The engine behind the Markdown Library app.
//!
//! A *job* names source folders, an output folder and a set of choices. Running a
//! job converts new and changed files, mirrors the folder structure, and records
//! what happened so that the next run only does what is needed.
//!
//! Converters run in separate worker processes (`mdlib worker`), so a file that
//! crashes or hangs a converter cannot take the run down with it.

pub mod api;
pub mod clean;
pub mod config;
pub mod convert;
pub mod describe;
pub mod library;
pub mod linked;
pub mod ooxml;
pub mod output;
pub mod pictures;
pub mod pool;
pub mod proto;
pub mod quality;
pub mod run;
pub mod scan;
pub mod schedule;
pub mod state;
pub mod tools;
pub mod util;
pub mod watch;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Raise this when the layout of the generated markdown changes, so that
/// existing files are recognised as made by an older version.
pub const OUTPUT_FORMAT: u32 = 1;
