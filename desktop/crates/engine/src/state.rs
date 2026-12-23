//! What each job knows about its files and past runs, in one SQLite file per job.

use crate::config::Home;
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use std::collections::HashMap;

pub struct State(pub Connection);

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct FileRow {
    pub rel: String,
    pub zip: Option<String>,
    pub shown_as: String,
    pub ext: String,
    pub size: u64,
    pub mtime: i64,
    pub hash: String,
    /// The markdown file, relative to the output folder.
    pub out: String,
    pub out_hash: String,
    pub settings: String,
    /// `ok`, `failed`, `busy`, `deleted` or `outside`.
    pub status: String,
    pub tool: String,
    pub tool_version: String,
    pub warnings: Vec<String>,
    pub error: String,
    pub attempts: Vec<Attempt>,
    pub words: u64,
    pub pages: u64,
    pub ms: u64,
    pub pictures: u64,
    pub title: String,
    pub converted_at: String,
    pub deleted_at: String,
}

#[derive(Debug, Clone, Default, Serialize, serde::Deserialize, PartialEq)]
pub struct Attempt {
    pub tool: String,
    pub result: String,
    pub ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, serde::Deserialize, PartialEq)]
pub struct PictureRow {
    pub n: u64,
    pub id: String,
    /// The file name inside the document's picture folder.
    pub file: String,
    pub page: Option<u32>,
    pub text: String,
    pub description: String,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct RunRow {
    pub id: i64,
    pub trigger: String,
    pub started: String,
    pub finished: String,
    /// `running`, `done`, `cancelled`, `failed` or `interrupted`.
    pub state: String,
    pub phase: String,
    pub total: u64,
    pub done: u64,
    pub converted: u64,
    pub failed: u64,
    pub unchanged: u64,
    pub deleted: u64,
    pub current: String,
    pub message: String,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS files(
  rel TEXT PRIMARY KEY, zip TEXT, shown_as TEXT, ext TEXT, size INTEGER, mtime INTEGER, hash TEXT,
  out TEXT, out_hash TEXT, settings TEXT, status TEXT, tool TEXT, tool_version TEXT, warnings TEXT,
  error TEXT, attempts TEXT, words INTEGER, pages INTEGER, ms INTEGER, pictures INTEGER, title TEXT,
  converted_at TEXT, deleted_at TEXT) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS files_zip ON files(zip);
CREATE INDEX IF NOT EXISTS files_status ON files(status);
CREATE TABLE IF NOT EXISTS pictures(
  rel TEXT, n INTEGER, id TEXT, file TEXT, page INTEGER, text TEXT, description TEXT,
  PRIMARY KEY(rel, n)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS descriptions(id TEXT, asked TEXT, text TEXT, PRIMARY KEY(id, asked)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS zips(rel TEXT PRIMARY KEY, size INTEGER, mtime INTEGER, choice TEXT, problems TEXT) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS runs(
  id INTEGER PRIMARY KEY, trigger TEXT, started TEXT, finished TEXT DEFAULT '', state TEXT, phase TEXT DEFAULT '',
  total INTEGER DEFAULT 0, done INTEGER DEFAULT 0, converted INTEGER DEFAULT 0, failed INTEGER DEFAULT 0,
  unchanged INTEGER DEFAULT 0, deleted INTEGER DEFAULT 0, current TEXT DEFAULT '', message TEXT DEFAULT '',
  cancel INTEGER DEFAULT 0);
CREATE VIRTUAL TABLE IF NOT EXISTS search USING fts5(rel UNINDEXED, title, body, tokenize='unicode61 remove_diacritics 2');
";

const FILE_COLS: &str = "rel,zip,shown_as,ext,size,mtime,hash,out,out_hash,settings,status,tool,tool_version,\
warnings,error,attempts,words,pages,ms,pictures,title,converted_at,deleted_at";

fn file_row(r: &Row) -> rusqlite::Result<FileRow> {
    let json = |s: String| s;
    Ok(FileRow {
        rel: r.get(0)?, zip: r.get(1)?, shown_as: r.get(2)?, ext: r.get(3)?,
        size: r.get::<_, i64>(4)? as u64, mtime: r.get(5)?, hash: r.get(6)?, out: r.get(7)?,
        out_hash: r.get(8)?, settings: r.get(9)?, status: r.get(10)?, tool: r.get(11)?, tool_version: r.get(12)?,
        warnings: serde_json::from_str(&json(r.get(13)?)).unwrap_or_default(),
        error: r.get(14)?,
        attempts: serde_json::from_str(&json(r.get(15)?)).unwrap_or_default(),
        words: r.get::<_, i64>(16)? as u64, pages: r.get::<_, i64>(17)? as u64, ms: r.get::<_, i64>(18)? as u64,
        pictures: r.get::<_, i64>(19)? as u64, title: r.get(20)?, converted_at: r.get(21)?, deleted_at: r.get(22)?,
    })
}

const RUN_COLS: &str = "id,trigger,started,finished,state,phase,total,done,converted,failed,unchanged,deleted,current,message";

fn run_row(r: &Row) -> rusqlite::Result<RunRow> {
    let n = |i: usize| r.get::<_, i64>(i).map(|v| v as u64);
    Ok(RunRow {
        id: r.get(0)?, trigger: r.get(1)?, started: r.get(2)?, finished: r.get(3)?, state: r.get(4)?, phase: r.get(5)?,
        total: n(6)?, done: n(7)?, converted: n(8)?, failed: n(9)?, unchanged: n(10)?, deleted: n(11)?,
        current: r.get(12)?, message: r.get(13)?,
    })
}

impl State {
    pub fn open(home: &Home, job: &str) -> Result<Self> {
        let path = home.state_file(job);
        std::fs::create_dir_all(path.parent().unwrap())?;
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(20))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.execute_batch(SCHEMA)?;
        Ok(Self(db))
    }

    pub fn files(&self) -> Result<HashMap<String, FileRow>> {
        let mut q = self.0.prepare(&format!("SELECT {FILE_COLS} FROM files"))?;
        let rows = q.query_map([], file_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().map(|r| (r.rel.clone(), r)).collect())
    }
    /// Files with one of these states, in path order.
    pub fn files_with(&self, states: &[&str]) -> Result<Vec<FileRow>> {
        let list = states.iter().map(|s| format!("'{s}'")).collect::<Vec<_>>().join(",");
        let mut q = self.0.prepare(&format!("SELECT {FILE_COLS} FROM files WHERE status IN ({list}) ORDER BY rel"))?;
        Ok(q.query_map([], file_row)?.collect::<rusqlite::Result<_>>()?)
    }
    pub fn file_by_out(&self, out: &str) -> Result<Option<FileRow>> {
        Ok(self
            .0
            .query_row(&format!("SELECT {FILE_COLS} FROM files WHERE out=?1 LIMIT 1"), [out], file_row)
            .optional()?)
    }
    pub fn put_file(&self, f: &FileRow) -> Result<()> {
        let marks = (1..=23).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",");
        self.0.prepare_cached(&format!("INSERT OR REPLACE INTO files({FILE_COLS}) VALUES({marks})"))?.execute(params![
            f.rel, f.zip, f.shown_as, f.ext, f.size as i64, f.mtime, f.hash, f.out, f.out_hash, f.settings, f.status,
            f.tool, f.tool_version, serde_json::to_string(&f.warnings)?, f.error, serde_json::to_string(&f.attempts)?,
            f.words as i64, f.pages as i64, f.ms as i64, f.pictures as i64, f.title, f.converted_at, f.deleted_at
        ])?;
        Ok(())
    }
    pub fn forget(&self, rel: &str) -> Result<()> {
        self.0.execute("DELETE FROM files WHERE rel=?1", [rel])?;
        self.0.execute("DELETE FROM pictures WHERE rel=?1", [rel])?;
        self.set_search(rel, None)
    }

    pub fn put_pictures(&self, rel: &str, pics: &[PictureRow]) -> Result<()> {
        self.0.execute("DELETE FROM pictures WHERE rel=?1", [rel])?;
        for p in pics {
            self.0.execute(
                "INSERT INTO pictures(rel,n,id,file,page,text,description) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![rel, p.n as i64, p.id, p.file, p.page, p.text, p.description],
            )?;
        }
        Ok(())
    }
    pub fn pictures(&self, rel: &str) -> Result<Vec<PictureRow>> {
        let mut q = self.0.prepare("SELECT n,id,file,page,text,description FROM pictures WHERE rel=?1 ORDER BY n")?;
        Ok(q.query_map([rel], |r| {
            Ok(PictureRow {
                n: r.get::<_, i64>(0)? as u64, id: r.get(1)?, file: r.get(2)?, page: r.get(3)?, text: r.get(4)?, description: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    /// A description already written for the same picture and question, so the
    /// AI is not asked twice even when the document is converted again.
    pub fn known_description(&self, id: &str, asked: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row("SELECT text FROM descriptions WHERE id=?1 AND asked=?2", [id, asked], |r| r.get(0))
            .optional()?)
    }
    pub fn remember_description(&self, id: &str, asked: &str, text: &str) -> Result<()> {
        self.0.execute("INSERT OR REPLACE INTO descriptions VALUES(?1,?2,?3)", [id, asked, text])?;
        Ok(())
    }

    pub fn set_search(&self, rel: &str, text: Option<(&str, &str)>) -> Result<()> {
        self.0.execute("DELETE FROM search WHERE rel=?1", [rel])?;
        if let Some((title, body)) = text {
            self.0.execute("INSERT INTO search(rel,title,body) VALUES(?1,?2,?3)", [rel, title, body])?;
        }
        Ok(())
    }
    /// Find documents holding every word. Returns (rel, extract).
    pub fn search(&self, words: &str, limit: usize) -> Result<Vec<(String, String)>> {
        let query = words
            .split_whitespace()
            .map(|w| format!("\"{}\"*", w.replace('"', "")))
            .filter(|w| w.len() > 3)
            .collect::<Vec<_>>()
            .join(" ");
        if query.is_empty() {
            return Ok(vec![]);
        }
        let mut q = self.0.prepare(
            "SELECT rel, snippet(search, 2, '\u{1}', '\u{2}', ' … ', 18) FROM search WHERE search MATCH ?1 ORDER BY rank LIMIT ?2",
        )?;
        Ok(q.query_map(params![query, limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn start_run(&self, trigger: &str) -> Result<i64> {
        self.0.execute(
            "UPDATE runs SET state='interrupted', finished=?1, message='The app or PC stopped during this run. The next run carries on.' WHERE state='running'",
            [crate::util::now()],
        )?;
        self.0.execute(
            "INSERT INTO runs(trigger,started,state,phase) VALUES(?1,?2,'running','Looking for files')",
            [trigger, &crate::util::now()],
        )?;
        let id = self.0.last_insert_rowid();
        self.0.execute("DELETE FROM runs WHERE id < ?1 - 500", [id])?;
        Ok(id)
    }
    /// Save progress. Returns true when someone has asked the run to stop.
    pub fn save_run(&self, r: &RunRow) -> Result<bool> {
        self.0.prepare_cached(
            "UPDATE runs SET finished=?2,state=?3,phase=?4,total=?5,done=?6,converted=?7,failed=?8,unchanged=?9,deleted=?10,current=?11,message=?12 WHERE id=?1",
        )?.execute(params![
            r.id, r.finished, r.state, r.phase, r.total as i64, r.done as i64, r.converted as i64, r.failed as i64,
            r.unchanged as i64, r.deleted as i64, r.current, r.message
        ])?;
        Ok(self.0.query_row("SELECT cancel FROM runs WHERE id=?1", [r.id], |x| x.get::<_, i64>(0))? != 0)
    }
    pub fn ask_to_stop(&self) -> Result<()> {
        self.0.execute("UPDATE runs SET cancel=1 WHERE state='running'", [])?;
        Ok(())
    }
    pub fn runs(&self, limit: usize) -> Result<Vec<RunRow>> {
        let mut q = self.0.prepare(&format!("SELECT {RUN_COLS} FROM runs ORDER BY id DESC LIMIT ?1"))?;
        Ok(q.query_map([limit as i64], run_row)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn zip(&self, rel: &str) -> Result<Option<(u64, i64, String)>> {
        Ok(self
            .0
            .query_row("SELECT size,mtime,choice FROM zips WHERE rel=?1", [rel], |r| {
                Ok((r.get::<_, i64>(0)? as u64, r.get(1)?, r.get(2)?))
            })
            .optional()?)
    }
    pub fn put_zip(&self, rel: &str, size: u64, mtime: i64, choice: &str, problems: &[String]) -> Result<()> {
        self.0.execute(
            "INSERT OR REPLACE INTO zips(rel,size,mtime,choice,problems) VALUES(?1,?2,?3,?4,?5)",
            params![rel, size as i64, mtime, choice, serde_json::to_string(problems)?],
        )?;
        Ok(())
    }
    pub fn forget_zip(&self, rel: &str) -> Result<()> {
        self.0.execute("DELETE FROM zips WHERE rel=?1", [rel])?;
        Ok(())
    }
    pub fn zip_problems(&self) -> Result<Vec<(String, Vec<String>)>> {
        let mut q = self.0.prepare("SELECT rel,problems FROM zips WHERE problems<>'[]' ORDER BY rel")?;
        let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().map(|(a, b)| (a, serde_json::from_str(&b).unwrap_or_default())).collect())
    }
    pub fn counts(&self) -> Result<HashMap<String, u64>> {
        let mut q = self.0.prepare("SELECT status, count(*) FROM files GROUP BY status")?;
        Ok(q.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)))?.collect::<rusqlite::Result<_>>()?)
    }
}
