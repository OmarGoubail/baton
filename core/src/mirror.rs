//! A bare mirror of the repo at `<home>/repos/<owner>__<name>.git` that holds every tracked
//! PR's head under `refs/pull/<n>/head` and each PR's base branch. Diffs come from it, and
//! brief agents read code from it, so nothing touches your own clone. When Settings names a
//! local clone (or `$BATON_REPO` does), the mirror borrows its objects instead of downloading
//! the repo again.

use std::path::PathBuf;
use std::process::Command;

use crate::{Pr, REPO};

pub fn path() -> PathBuf {
    let p = crate::home().join("repos").join(format!("{}.git", crate::repo().replace('/', "__")));
    // Baton once kept a single mirror at <home>/repo.git; it becomes this repo's.
    let old = crate::home().join("repo.git");
    if !p.exists() && old.join("HEAD").exists() {
        let _ = std::fs::create_dir_all(crate::home().join("repos"));
        let _ = std::fs::rename(&old, &p);
    }
    p
}

/// Your own clone of the repo, from Settings or `$BATON_REPO`, with `~` expanded.
pub fn checkout() -> Option<PathBuf> {
    let raw = crate::db::setting("checkout").filter(|c| !c.trim().is_empty()).or_else(|| std::env::var("BATON_REPO").ok())?;
    let home = std::env::var("HOME").unwrap_or_default();
    Some(PathBuf::from(raw.trim().replacen('~', &home, 1)))
}

/// `owner/name` of the GitHub repo your clone's `origin` points at.
pub fn origin_repo() -> Option<String> {
    let out = Command::new("git").arg("-C").arg(checkout()?).args(["remote", "get-url", "origin"]).output().ok()?;
    let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let rest = url.split_once("github.com").map(|(_, r)| r.trim_start_matches([':', '/']))?;
    let repo = rest.trim_end_matches(".git").trim_end_matches('/');
    (repo.split('/').count() == 2).then(|| repo.to_string())
}

fn git(args: &[&str]) -> Result<String, String> {
    let out = Command::new("git").arg("-C").arg(path()).args(args).output().map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Creates the mirror on first use, with the checkout's remote URL so the same credentials work.
fn ensure() -> Result<(), String> {
    let p = path();
    if p.join("HEAD").exists() {
        return Ok(());
    }
    let _ = std::fs::create_dir_all(p.parent().unwrap_or(&p));
    let ok = Command::new("git").args(["init", "-q", "--bare"]).arg(&p).status().map_err(|e| format!("git: {e}"))?.success();
    if !ok {
        return Err("git init failed".into());
    }
    // Borrow your clone's objects and its remote URL only when it is a clone of this repo.
    let co = checkout().filter(|_| origin_repo().is_some_and(|r| r.eq_ignore_ascii_case(&crate::repo())));
    let url = co
        .as_ref()
        .and_then(|co| Command::new("git").arg("-C").arg(co).args(["remote", "get-url", "origin"]).output().ok())
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| format!("https://github.com/{REPO}.git"));
    if let Some(objects) = co.map(|co| co.join(".git/objects")).filter(|o| o.is_dir()) {
        let _ = std::fs::create_dir_all(p.join("objects/info"));
        let _ = std::fs::write(p.join("objects/info/alternates"), format!("{}\n", objects.display()));
    }
    git(&["remote", "add", "origin", &url])?;
    Ok(())
}

/// Fetches the heads and base branches of these PRs in one `git fetch`.
pub fn fetch(prs: &[&Pr]) -> Result<(), String> {
    ensure()?;
    let mut refs: Vec<String> = prs.iter().map(|p| format!("+refs/pull/{0}/head:refs/pull/{0}/head", p.number)).collect();
    let mut bases: Vec<&str> = prs.iter().map(|p| p.base.as_str()).filter(|b| !b.is_empty()).collect();
    bases.sort();
    bases.dedup();
    refs.extend(bases.iter().map(|b| format!("+refs/heads/{b}:refs/heads/{b}")));
    let mut args = vec!["fetch", "-q", "--no-tags", "--prune", "origin"];
    args.extend(refs.iter().map(String::as_str));
    git(&args).map(|_| ())
}

/// The PR's diff as GitHub shows it: its head against the merge base with its base branch.
pub fn diff(pr: &Pr) -> Result<String, String> {
    let base = format!("refs/heads/{}", pr.base);
    let mb = git(&["merge-base", &base, &pr.head_sha])?;
    git(&["diff", "--no-color", "--no-ext-diff", "-M", mb.trim(), &pr.head_sha])
}

/// The merge base, for briefs: `git diff <it> <head>` is the PR's diff. A PR opened from a
/// link isn't in the mirror yet, so a miss fetches it once and asks again.
pub fn merge_base(pr: &Pr) -> Option<String> {
    let base = || git(&["merge-base", &format!("refs/heads/{}", pr.base), &pr.head_sha]).ok().map(|s| s.trim().to_string());
    base().or_else(|| fetch(&[pr]).ok().and_then(|_| base()))
}
