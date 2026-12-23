//! Messages between the engine and a worker process.
//!
//! One JSON request per line goes to the worker's stdin. The worker writes the
//! answer to `reply_to` and then prints `DONE_MARK` with the request number, so
//! that anything a converter library prints cannot corrupt the conversation.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const DONE_MARK: &str = "@@mdlib-done ";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub op: Op,
    pub path: PathBuf,
    /// A scratch folder for pictures and temporary files.
    pub work_dir: PathBuf,
    pub reply_to: PathBuf,
    pub options: Options,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Convert { tool: String },
    /// Read the words in one picture.
    ReadPicture,
    /// Take pictures of the PDF pages that are mostly graphic.
    SnapshotPages { max_chars: usize, dpi: u32 },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub ocr: String,
    pub ocr_languages: Vec<String>,
    pub ocr_dpi: u32,
    pub ocr_best_models: bool,
    pub pdf_tables: bool,
    pub keep_headers_footers: bool,
    pub keep_links: bool,
    pub max_pages: usize,
    pub passwords: Vec<String>,
    pub want_pictures: bool,
    pub threads: usize,
    pub timeout_secs: u64,
    /// Extra settings passed straight to the converter library, as JSON.
    pub xberg: Option<serde_json::Value>,
    pub liteparse: Option<serde_json::Value>,
    /// Command for tools that are separate programs.
    pub command: Option<Command>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Command {
    pub program: String,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Reply {
    pub ok: bool,
    pub error: String,
    pub text: String,
    pub tool_version: String,
    pub title: String,
    pub pages: usize,
    pub pictures: Vec<Picture>,
    pub warnings: Vec<String>,
}

/// A picture found in a document. In the text its place is marked `mdpic:N`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Picture {
    pub n: usize,
    pub file: PathBuf,
    pub page: Option<u32>,
    pub alt: String,
    /// Its words are already in the text, so there is no need to read it again.
    pub already_read: bool,
}

/// Markers at the start of a warning that the engine acts on.
pub const INCOMPLETE: &str = "incomplete: ";
pub const UNSURE: &str = "unsure: ";
