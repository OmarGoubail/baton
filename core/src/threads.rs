//! Links each PR to the agent thread that owns it, and that thread to its workstream.
//!
//! A `Thread:` line (or any ampcode.com thread URL) in the PR body wins. Otherwise Baton finds
//! the threads that mention the PR and keeps the one that names its branch most.
//! The workstream is the thread's top ancestor below the root orchestrator thread.

use std::collections::HashMap;
use std::process::Command;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Pr, ThreadRef, par_map};

#[derive(Default, Clone)]
pub struct Link {
    pub thread: Option<ThreadRef>,
    pub workstream: Option<ThreadRef>,
    pub by: Option<String>,
}

fn amp(args: &[&str]) -> Option<Value> {
    let out = Command::new("amp").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

fn url(id: &str) -> String {
    format!("https://ampcode.com/threads/{id}")
}

/// The first Amp thread ID in a PR body, preferring a `Thread:` line.
fn from_body(body: &str) -> Option<String> {
    let find = |s: &str| s.find("T-").map(|i| s[i..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>()).filter(|id| id.len() >= 38);
    body.lines().find(|l| l.trim_start().to_lowercase().starts_with("thread:")).and_then(find).or_else(|| {
        body.split("ampcode.com/threads/").nth(1).and_then(find)
    })
}

/// Threads that mention the PR, as (id, title). A review thread stands for its parent, the
/// thread that opened the PR and started the review; Baton's own brief threads don't count.
fn candidates(tree: &Tree, p: &Pr) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for q in [format!("\"#{}\"", p.number), p.number.to_string()] {
        for h in amp(&["threads", "search", &q, "--json", "-n", "15"]).and_then(|v| v.as_array().cloned()).unwrap_or_default() {
            let mut id = h["id"].as_str().unwrap_or_default().to_string();
            let mut title = h["title"].as_str().unwrap_or_default().to_string();
            if title.to_lowercase().contains("review") {
                match tree.parents.get(&id) {
                    Some(parent) => (id, title) = parent.clone(),
                    None => continue,
                }
            }
            if !id.is_empty() && !title.starts_with("Baton brief") && !out.iter().any(|o| o.0 == id) {
                out.push((id, title));
            }
        }
    }
    out
}

/// The thread that made the PR: of the threads that mention it, the one that names its branch
/// most. The thread that wrote, pushed and fixed a branch names it dozens of times; one that
/// only links the PR, such as an orchestrator or a status update, names it once or twice.
/// `texts` holds each candidate's export.
fn owner(tree: &Tree, p: &Pr, cands: &[(String, String)], texts: &HashMap<String, String>) -> Option<(String, String)> {
    let score = |id: &String| texts.get(id).map_or(0, |t| t.matches(p.head.as_str()).count());
    cands.iter().filter(|c| score(&c.0) > 0).max_by_key(|c| (score(&c.0), tree.parents.contains_key(&c.0))).or_else(|| cands.iter().find(|c| tree.parents.contains_key(&c.0))).or(cands.first()).cloned()
}

#[derive(Serialize, Deserialize, Default)]
struct Tree {
    /// child → (parent id, parent title)
    parents: HashMap<String, (String, String)>,
    titles: HashMap<String, String>,
}

/// Parent links for your recent threads, from `amp threads search parent:<id>`. Cached for 10 minutes.
fn tree() -> Tree {
    if let Some((json, at)) = crate::db::kv("thread_tree") {
        if crate::db::now().saturating_sub(at) < 600 {
            if let Ok(t) = serde_json::from_str(&json) {
                return t;
            }
        }
    }
    let list = amp(&["threads", "list", "--json", "--limit", "150"]).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let threads: Vec<(String, String)> = list
        .iter()
        .map(|t| (t["id"].as_str().unwrap_or_default().to_string(), t["title"].as_str().unwrap_or_default().to_string()))
        .filter(|(id, _)| !id.is_empty())
        .collect();
    let mut tree = Tree::default();
    for (id, title) in &threads {
        tree.titles.insert(id.clone(), title.clone());
    }
    let children = par_map(&threads, 8, |(id, _)| {
        let q = format!("parent:{id}");
        amp(&["threads", "search", &q, "--json", "-n", "100"]).and_then(|v| v.as_array().cloned()).unwrap_or_default()
    });
    // `parent:` returns every descendant, not only direct children, so collect each thread's
    // ancestors and keep the deepest one (the ancestor with the most ancestors of its own).
    let mut ancestors: HashMap<String, Vec<String>> = HashMap::new();
    for ((pid, _), kids) in threads.iter().zip(children) {
        for k in kids {
            if let Some(kid) = k["id"].as_str() {
                ancestors.entry(kid.to_string()).or_default().push(pid.clone());
                if let Some(t) = k["title"].as_str() {
                    tree.titles.insert(kid.to_string(), t.to_string());
                }
            }
        }
    }
    for (kid, ancs) in &ancestors {
        let depth = |a: &String| ancestors.get(a).map_or(0, Vec::len);
        if let Some(p) = ancs.iter().max_by_key(|a| depth(a)) {
            tree.parents.insert(kid.clone(), (p.clone(), tree.titles.get(p).cloned().unwrap_or_default()));
        }
    }
    let _ = crate::db::set_kv("thread_tree", &serde_json::to_string(&tree).unwrap_or_default());
    tree
}

fn title_of(id: &str) -> Option<String> {
    let q = format!("id:{id}");
    amp(&["threads", "search", &q, "--json", "-n", "1"])?.get(0)?["title"].as_str().map(String::from)
}

/// How a link made by a `pr-<number>` label shows in `Item::linked_by`.
pub const LABEL: &str = "claimed";

/// The label a thread carries for a PR it owns.
pub fn label(number: u32) -> String {
    format!("pr-{number}")
}

/// The thread that claimed the PR with a `pr-<number>` label, the most recently updated if
/// several did.
fn claimed(number: u32) -> Option<(String, String)> {
    let q = format!("label:{}", label(number));
    let v = amp(&["threads", "search", &q, "--json", "-n", "1"])?;
    let t = v.get(0)?;
    Some((t["id"].as_str()?.to_string(), t["title"].as_str().unwrap_or_default().to_string()))
}

/// Labels the thread with `pr-<number>` for each PR, so Baton links them to it for good.
pub fn claim(thread: &str, numbers: &[u32]) -> Result<(), String> {
    if crate::demo::on() { return Err(crate::demo::NOT_SENT.into()); }
    let labels: Vec<String> = numbers.iter().map(|n| label(*n)).collect();
    let mut args = vec!["threads", "label", thread];
    args.extend(labels.iter().map(String::as_str));
    let out = Command::new("amp").args(&args).output().map_err(|e| format!("amp: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(())
}

/// A thread's export as text, or empty when Amp can't export it.
fn export(id: &str) -> String {
    Command::new("amp").args(["threads", "export", id]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// The agent's last known state, from the thread export.
fn state(id: &str) -> Option<String> {
    let v = amp(&["threads", "export", id])?;
    v["meta"]["lastKnownAgentState"]["state"].as_str().map(String::from)
}

pub fn link(prs: &[&Pr]) -> Vec<Link> {
    let tree = tree();
    // A PR's owner rarely changes, so it's kept for a day; a new head branch looks again.
    let key = |p: &Pr| format!("owner:{}:{}", p.number, p.head);
    let cached = |p: &Pr| crate::db::kv(&key(p)).filter(|(_, at)| crate::db::now().saturating_sub(*at) < 86_400).and_then(|(v, _)| v.split_once('\t').map(|(a, b)| (a.to_string(), b.to_string())));
    // A thread labelled `pr-<number>` claimed the PR itself, with `baton claim`: that wins.
    let labelled: Vec<Option<(String, String)>> = par_map(prs, 8, |p| claimed(p.number));
    let guess = |p: &Pr, l: &Option<(String, String)>| l.is_none() && from_body(&p.body).is_none() && cached(p).is_none();
    let cands: Vec<Vec<(String, String)>> = par_map(&prs.iter().zip(&labelled).collect::<Vec<_>>(), 8, |(p, l)| if guess(p, l) { candidates(&tree, p) } else { Vec::new() });
    let mut ids: Vec<String> = cands.iter().flatten().map(|c| c.0.clone()).collect();
    ids.sort();
    ids.dedup();
    let texts: HashMap<String, String> = ids.iter().cloned().zip(par_map(&ids, 8, |id| export(id))).collect();
    let found: Vec<Option<(String, String, String)>> = prs
        .iter()
        .zip(&cands)
        .zip(labelled)
        .map(|((p, c), l)| {
            if let Some((id, title)) = l {
                return Some((id, title, LABEL.to_string()));
            }
            if let Some(id) = from_body(&p.body) {
                let title = tree.titles.get(&id).cloned().or_else(|| title_of(&id)).unwrap_or_else(|| id.clone());
                return Some((id, title, "pr body".to_string()));
            }
            if let Some((id, title)) = cached(p) {
                return Some((id, title, "branch mentions".to_string()));
            }
            let (id, title) = owner(&tree, p, c, &texts)?;
            let _ = crate::db::set_kv(&key(p), &format!("{id}\t{title}"));
            Some((id, title, "branch mentions".to_string()))
        })
        .collect();
    let mut ids: Vec<String> = found.iter().flatten().map(|f| f.0.clone()).collect();
    ids.sort();
    ids.dedup();
    let states: HashMap<String, Option<String>> = ids.iter().cloned().zip(par_map(&ids, 8, |id| state(id))).collect();

    found
        .into_iter()
        .map(|f| {
            let Some((id, title, by)) = f else { return Link::default() };
            // Walk up to the thread just below the top of the tree.
            let mut ws = (id.clone(), title.clone());
            while let Some(parent) = tree.parents.get(&ws.0) {
                if !tree.parents.contains_key(&parent.0) {
                    break;
                }
                ws = parent.clone();
            }
            let thread = ThreadRef { url: url(&id), id: id.clone(), title, state: states.get(&id).cloned().flatten() };
            let workstream = ThreadRef { url: url(&ws.0), id: ws.0, title: ws.1, state: None };
            Link { thread: Some(thread), workstream: Some(workstream), by: Some(by) }
        })
        .collect()
}

/// Something said in a thread, and when (RFC 3339).
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Said {
    pub at: String,
    pub text: String,
}

/// What you need to pick a thread back up: what it's doing now, what you last asked, and
/// what the agent said since.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CatchUp {
    pub id: String,
    pub title: String,
    pub url: String,
    /// The agent's state, such as "idle", "running_tools" or "streaming".
    pub state: Option<String>,
    /// The thread's own status line, such as "Waiting on #36701 flake check".
    pub status: Option<String>,
    /// The thread ended its turn on a question or decision for you.
    pub waiting: bool,
    pub updated: Option<String>,
    /// Your last message, whether you typed it or Baton sent it.
    pub you: Option<Said>,
    /// The agent's messages since yours, oldest first, at most four.
    pub since: Vec<Said>,
}

impl CatchUp {
    pub fn running(&self) -> bool {
        self.state.as_deref().is_some_and(|s| s != "idle" && s != "error")
    }
}

/// The text a message shows a person: its text blocks, without Amp's tags, attachment notes
/// and suggested replies.
fn shown(m: &Value) -> String {
    let mut out = Vec::new();
    for c in m["content"].as_array().into_iter().flatten() {
        let Some(t) = c["text"].as_str().filter(|_| c["type"] == "text") else { continue };
        let t = t.trim();
        if t.is_empty() || t.starts_with("<amp_") || t.starts_with("Amp attachment") || t.starts_with("Another language model") {
            continue;
        }
        out.push(t.split("<suggested-replies>").next().unwrap_or(t).trim().to_string());
    }
    out.join("\n\n").trim().to_string()
}

/// Reads a thread's export. Takes a few seconds, so call it off the UI thread.
pub fn catch_up(id: &str) -> Option<CatchUp> {
    if crate::demo::on() { return crate::demo::catch_up(id); }
    let v = amp(&["threads", "export", id])?;
    let meta = &v["meta"];
    let msgs = v["messages"].as_array().cloned().unwrap_or_default();
    let said = |m: &Value| Said { at: m["createdAt"].as_str().unwrap_or_default().to_string(), text: shown(m) };
    // A user message with text is yours; one with only tool results is the agent's own work.
    let last_you = msgs.iter().rposition(|m| m["role"] == "user" && !shown(m).is_empty());
    let after = last_you.map_or(0, |i| i + 1);
    let mut since: Vec<Said> = msgs[after..].iter().filter(|m| m["role"] == "assistant").map(said).filter(|s| !s.text.is_empty()).collect();
    since.drain(..since.len().saturating_sub(4));
    let status = &meta["statusMessage"];
    Some(CatchUp {
        id: id.to_string(),
        title: v["title"].as_str().unwrap_or_default().to_string(),
        url: url(id),
        state: meta["lastKnownAgentState"]["state"].as_str().map(String::from),
        status: status["text"].as_str().filter(|t| !t.is_empty()).map(String::from),
        waiting: status["waitingOnInput"].as_bool().unwrap_or(false),
        updated: meta["lastKnownAgentState"]["updatedAt"].as_str().or(v["updatedAt"].as_str()).map(String::from),
        you: last_you.map(|i| said(&msgs[i])),
        since,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thread_that_names_the_branch_most_owns_the_pr() {
        let p = Pr { number: 1186, head: "maya/search-1".into(), ..Default::default() };
        // Search ranks the orchestrator first because it links the PR in a status update.
        let cands = vec![("T-billing".to_string(), "Billing".to_string()), ("T-search".to_string(), "Search v2".to_string())];
        let mut tree = Tree::default();
        tree.parents.insert("T-billing".into(), ("T-root".into(), "Root".into()));
        let texts = HashMap::from([
            ("T-billing".to_string(), "see #1186 on maya/search-1".to_string()),
            ("T-search".to_string(), "git push maya/search-1; gh pr create --head maya/search-1; fix maya/search-1".to_string()),
        ]);
        assert_eq!(owner(&tree, &p, &cands, &texts).map(|o| o.1).as_deref(), Some("Search v2"));
        // With no export naming the branch, a thread in your tree still beats the first hit.
        let none = HashMap::new();
        assert_eq!(owner(&tree, &p, &cands.iter().rev().cloned().collect::<Vec<_>>(), &none).map(|o| o.1).as_deref(), Some("Billing"));
    }
}
