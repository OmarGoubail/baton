//! Everything Baton keeps, in one SQLite file: the last snapshot, diffs and briefs per head
//! commit, the thread tree cache, what you last saw of each PR, drafts, and settings.
//! Each call opens its own connection, so the app's threads and the CLI can share the file.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

use crate::{Brief, Pr};

const SCHEMA: &str = "
create table if not exists kv (key text primary key, value text not null, at integer not null);
create table if not exists diffs (pr integer not null, head_sha text not null, patch text not null, at integer not null, primary key (pr, head_sha));
create table if not exists briefs (pr integer not null, head_sha text not null, json text not null, at integer not null, primary key (pr, head_sha));
create table if not exists seen (pr integer primary key, head_sha text not null, at integer not null);
create table if not exists drafts (pr integer not null, kind text not null, body text not null, at integer not null, primary key (pr, kind));
create table if not exists settings (key text primary key, value text not null);
";

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn open() -> rusqlite::Result<Connection> {
    if crate::demo::on() {
        crate::demo::seed_once();
    }
    let dir = crate::home();
    let _ = std::fs::create_dir_all(&dir);
    let c = Connection::open(dir.join("baton.db"))?;
    c.busy_timeout(Duration::from_secs(5))?;
    c.execute_batch("pragma journal_mode = wal; pragma synchronous = normal;")?;
    c.execute_batch(SCHEMA)?;
    Ok(c)
}

fn with<T: Default>(f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> T {
    open().and_then(|c| f(&c)).unwrap_or_default()
}

/// A cached value and when it was written.
pub fn kv(key: &str) -> Option<(String, u64)> {
    with(|c| c.query_row("select value, at from kv where key = ?1", [key], |r| Ok((r.get(0)?, r.get(1)?))).optional())
}

pub fn set_kv(key: &str, value: &str) -> Result<(), String> {
    let c = open().map_err(|e| e.to_string())?;
    c.execute("insert or replace into kv values (?1, ?2, ?3)", params![key, value, now()]).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn diff(pr: &Pr) -> Option<String> {
    with(|c| c.query_row("select patch from diffs where pr = ?1 and head_sha = ?2", params![pr.number, pr.head_sha], |r| r.get(0)).optional())
}

pub fn has_diff(pr: &Pr) -> bool {
    with(|c| c.query_row("select 1 from diffs where pr = ?1 and head_sha = ?2", params![pr.number, pr.head_sha], |_| Ok(true)).optional()).unwrap_or(false)
}

/// Keeps one diff per PR: the one for its current head.
pub fn put_diff(pr: &Pr, patch: &str) -> bool {
    with(|c| {
        c.execute("delete from diffs where pr = ?1 and head_sha != ?2", params![pr.number, pr.head_sha])?;
        c.execute("insert or replace into diffs values (?1, ?2, ?3, ?4)", params![pr.number, pr.head_sha, patch, now()])?;
        Ok(true)
    })
}

pub fn brief(pr: &Pr) -> Option<Brief> {
    let json: Option<String> = with(|c| c.query_row("select json from briefs where pr = ?1 and head_sha = ?2", params![pr.number, pr.head_sha], |r| r.get(0)).optional());
    serde_json::from_str(&json?).ok()
}

pub fn put_brief(pr: u32, b: &Brief) -> Result<(), String> {
    let c = open().map_err(|e| e.to_string())?;
    let json = serde_json::to_string(b).map_err(|e| e.to_string())?;
    c.execute("insert or replace into briefs values (?1, ?2, ?3, ?4)", params![pr, b.head_sha, json, now()]).map_err(|e| e.to_string())?;
    Ok(())
}

/// The head commit you last opened this PR at.
pub fn seen(pr: u32) -> Option<String> {
    with(|c| c.query_row("select head_sha from seen where pr = ?1", [pr], |r| r.get(0)).optional())
}

pub fn mark_seen(pr: &Pr) {
    with(|c| c.execute("insert or replace into seen values (?1, ?2, ?3)", params![pr.number, pr.head_sha, now()]).map(|_| ()));
}

/// A draft you left unsent, by PR and kind ("action", "approve", "changes").
pub fn draft(pr: u32, kind: &str) -> Option<String> {
    with(|c| c.query_row("select body from drafts where pr = ?1 and kind = ?2", params![pr, kind], |r| r.get(0)).optional())
}

pub fn put_draft(pr: u32, kind: &str, body: &str) {
    with(|c| c.execute("insert or replace into drafts values (?1, ?2, ?3, ?4)", params![pr, kind, body, now()]).map(|_| ()));
}

pub fn drop_draft(pr: u32, kind: &str) {
    with(|c| c.execute("delete from drafts where pr = ?1 and kind = ?2", params![pr, kind]).map(|_| ()));
}

pub fn setting(key: &str) -> Option<String> {
    with(|c| c.query_row("select value from settings where key = ?1", [key], |r| r.get(0)).optional())
}

pub fn set_setting(key: &str, value: &str) {
    with(|c| c.execute("insert or replace into settings values (?1, ?2)", params![key, value]).map(|_| ()));
}

/// Copies the snapshot, briefs and diffs from the old `~/.cache/baton` files once.
pub fn import_legacy() {
    if crate::demo::on() {
        return;
    }
    if kv("imported_cache").is_some() {
        return;
    }
    let old = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".cache/baton");
    // A snapshot already here is newer than the old file.
    if kv("snapshot").is_none() {
        if let Ok(s) = std::fs::read_to_string(old.join("snapshot.json")) {
            let _ = set_kv("snapshot", &s);
        }
    }
    let snap: Option<crate::Snapshot> = kv("snapshot").and_then(|(s, _)| serde_json::from_str(&s).ok());
    for e in std::fs::read_dir(old.join("briefs")).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(n) = name.split('-').next().and_then(|n| n.parse::<u32>().ok()) else { continue };
        if let Some(b) = std::fs::read(e.path()).ok().and_then(|b| serde_json::from_slice::<Brief>(&b).ok()) {
            let _ = put_brief(n, &b);
        }
    }
    for i in snap.iter().flat_map(|s| &s.items) {
        let short = &i.pr.head_sha[..i.pr.head_sha.len().min(12)];
        if let Ok(p) = std::fs::read_to_string(old.join("diffs").join(format!("{}-{short}.diff", i.pr.number))) {
            put_diff(&i.pr, &p);
        }
    }
    let _ = set_kv("imported_cache", "1");
}
