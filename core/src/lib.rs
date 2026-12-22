//! Baton's core: syncs your PRs, review requests and your pod's PRs from GitHub, links each PR
//! to the agent thread that owns it, and works out who has the ball. The app and the `baton`
//! CLI both read the snapshot this writes.

pub mod act;
pub mod ask;
pub mod amp;
mod ball;
pub use ball::reviewed;
mod brief;
pub mod db;
pub mod demo;
pub mod detail;
mod github;
pub mod mirror;
pub mod sections;
pub mod threads;

use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub use ball::draft;
pub use detail::Comment;
pub use brief::{AMP_MODELS, Brief, CLAUDE_MODELS, DEFAULT_RULES, Look, brief_model, brief_prompt, load_brief, review_rules, save_brief, write_brief};

/// The GitHub repo Baton follows, as `owner/name`, written with `{REPO}` in format strings.
/// It reads Settings each time, so a change applies on the next call.
pub struct Repo;

impl std::fmt::Display for Repo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&repo())
    }
}

pub const REPO: Repo = Repo;

/// The repo from Settings, else the one your local clone's `origin` points at, else "".
pub fn repo() -> String {
    db::setting("repo").filter(|r| !r.trim().is_empty()).or_else(mirror::origin_repo).unwrap_or_default()
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Label {
    pub name: String,
    /// Hex without the `#`, as GitHub gives it.
    pub color: String,
}

/// One check on the head commit.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Check {
    pub name: String,
    /// "pass", "fail" or "pending".
    pub state: String,
    pub url: String,
    /// The check's own one-line title or description, such as "3 tests failed".
    pub summary: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Pr {
    pub number: u32,
    pub title: String,
    pub url: String,
    pub body: String,
    pub author: String,
    pub draft: bool,
    pub head: String,
    pub base: String,
    pub head_sha: String,
    pub additions: u32,
    pub deletions: u32,
    pub files: u32,
    pub review_decision: String,
    pub mergeable: String,
    /// The rollup state of the head commit's checks: SUCCESS, FAILURE, ERROR, PENDING, EXPECTED or "".
    pub checks: String,
    pub requested: Vec<String>,
    pub approved_by: Vec<String>,
    pub changes_by: Vec<String>,
    /// Unresolved review threads whose last comment is by someone other than the PR's author.
    pub waiting_threads: u32,
    pub updated_at: String,
    pub labels: Vec<Label>,
    /// Each reviewer's latest review: (login, APPROVED / CHANGES_REQUESTED / COMMENTED / …).
    pub reviews: Vec<(String, String)>,
    pub state: PrState,
    /// GitHub merges the PR on its own once checks and reviews pass (`gh pr merge --auto`).
    pub auto_merge: bool,
}

/// Where a PR is in its life. GitHub moves it from Open to Merged or Closed; Baton never
/// moves it back. Stored as GitHub's word (OPEN, MERGED, CLOSED); older snapshots have "",
/// which reads as Open, since they held only open PRs.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(from = "String", into = "String")]
pub enum PrState {
    #[default]
    Open,
    Merged,
    Closed,
}

impl From<String> for PrState {
    fn from(s: String) -> Self {
        match s.to_ascii_uppercase().as_str() {
            "MERGED" => PrState::Merged,
            "CLOSED" => PrState::Closed,
            _ => PrState::Open,
        }
    }
}

impl From<PrState> for String {
    fn from(s: PrState) -> Self {
        match s {
            PrState::Open => "OPEN",
            PrState::Merged => "MERGED",
            PrState::Closed => "CLOSED",
        }
        .into()
    }
}

impl Pr {
    /// `login`'s latest verdict on this PR: APPROVED or CHANGES_REQUESTED, if they gave one.
    pub fn verdict_of(&self, login: &str) -> Option<&str> {
        self.reviews.iter().find(|(who, _)| who.eq_ignore_ascii_case(login)).map(|(_, st)| st.as_str()).filter(|st| matches!(*st, "APPROVED" | "CHANGES_REQUESTED"))
    }

    /// Records `login`'s new verdict, as GitHub does: it replaces their last one and moves the
    /// approved and changes lists and the decision with it.
    pub fn set_verdict(&mut self, login: &str, state: &str) {
        match self.reviews.iter_mut().find(|(who, _)| who.eq_ignore_ascii_case(login)) {
            Some(r) => r.1 = state.to_string(),
            None => self.reviews.push((login.to_string(), state.to_string())),
        }
        self.approved_by.retain(|w| !w.eq_ignore_ascii_case(login));
        self.changes_by.retain(|w| !w.eq_ignore_ascii_case(login));
        match state {
            "APPROVED" => self.approved_by.push(login.to_string()),
            "CHANGES_REQUESTED" => self.changes_by.push(login.to_string()),
            _ => {}
        }
        self.review_decision = if !self.changes_by.is_empty() { "CHANGES_REQUESTED" } else if !self.approved_by.is_empty() { "APPROVED" } else { "REVIEW_REQUIRED" }.into();
    }

    pub fn is_open(&self) -> bool {
        self.state == PrState::Open
    }

    /// "Merged" or "Closed" once the PR is no longer open.
    pub fn ended(&self) -> Option<&'static str> {
        match self.state {
            PrState::Open => None,
            PrState::Merged => Some("Merged"),
            PrState::Closed => Some("Closed"),
        }
    }

    /// The PR merged or closed: nothing waits on it any more, and it can't merge again.
    pub fn end(&mut self, state: PrState) {
        self.state = state;
        self.auto_merge = false;
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Ball {
    You,
    Agent,
    Ci,
    Reviewer,
    Below,
    Ready,
    Draft,
}

impl Ball {
    pub fn label(self) -> &'static str {
        match self {
            Ball::You => "You",
            Ball::Agent => "Agent",
            Ball::Ci => "CI",
            Ball::Reviewer => "Reviewer",
            Ball::Below => "Below it",
            Ball::Ready => "Merge",
            Ball::Draft => "Draft",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Mine,
    ReviewRequest,
    Team,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    SendFailures,
    AskRebase,
    SendComments,
    AskSlackReview,
    StartReview,
    Merge,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Action::SendFailures => "Send failures to thread",
            Action::AskRebase => "Ask thread to rebase",
            Action::SendComments => "Send comments to thread",
            Action::AskSlackReview => "Ask for review on Slack",
            Action::StartReview => "Start review",
            Action::Merge => "Merge",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Stack {
    /// 1 is the bottom.
    pub pos: usize,
    pub len: usize,
    pub bottom: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ThreadRef {
    pub id: String,
    pub title: String,
    /// An Amp thread URL, or `claude --resume <id>` for a Claude Code session.
    pub url: String,
    /// The agent's last known state, such as "idle" or "running_tools".
    pub state: Option<String>,
}

impl ThreadRef {
    pub fn running(&self) -> bool {
        self.state.as_deref().is_some_and(|s| s != "idle" && s != "error")
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Item {
    pub pr: Pr,
    pub kind: Kind,
    pub ball: Ball,
    pub why: String,
    pub action: Option<Action>,
    pub stack: Option<Stack>,
    pub thread: Option<ThreadRef>,
    pub workstream: Option<ThreadRef>,
    /// How the thread was found: "pr body", "branch search", or none.
    pub linked_by: Option<String>,
}

impl Item {
    /// Whether this PR belongs in a view of `b`. An agent can be working on a PR whose ball is
    /// elsewhere (its checks fail, or it waits below), so Agent also takes every PR whose thread runs.
    pub fn shows_in(&self, b: Ball) -> bool {
        self.ball == b || (b == Ball::Agent && [&self.thread, &self.workstream].iter().any(|t| t.as_ref().is_some_and(|t| t.running())))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Snapshot {
    pub viewer: String,
    pub synced_at: u64,
    pub took_ms: u64,
    pub items: Vec<Item>,
    pub members: Vec<String>,
}

impl Snapshot {
    pub fn your_move(&self) -> Vec<&Item> {
        let mut v: Vec<&Item> = self.items.iter().filter(|i| i.ball == Ball::You).collect();
        // Your own blocked work first, then review requests, oldest request first.
        v.sort_by_key(|i| (i.kind != Kind::Mine, i.pr.number));
        v
    }

    pub fn get(&self, number: u32) -> Option<&Item> {
        self.items.iter().find(|i| i.pr.number == number)
    }
}

/// Where Baton keeps `baton.db` and the repo mirrors: $BATON_HOME, else Application Support on
/// macOS and ~/.local/share/baton elsewhere.
pub fn home() -> PathBuf {
    if demo::on() {
        return demo::home();
    }
    if let Ok(h) = std::env::var("BATON_HOME") {
        return PathBuf::from(h);
    }
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    if cfg!(target_os = "macos") { home.join("Library/Application Support/Baton") } else { home.join(".local/share/baton") }
}

/// The PR's diff at its current head, if Baton has it.
pub fn diff(pr: &Pr) -> Option<String> {
    db::diff(pr)
}

/// The PR as GitHub has it now, for the page you just opened: its state, reviews, mergeability
/// and head. Keeps the checks and review threads the sync found, which REST doesn't give, and
/// fetches the new head's diff when the branch moved. Off the UI thread.
pub fn refresh(pr: &Pr) -> Result<Pr, String> {
    if demo::on() {
        return Ok(pr.clone());
    }
    let mut now = github::one(pr.number)?;
    now.checks = pr.checks.clone();
    now.waiting_threads = pr.waiting_threads;
    if now.head_sha != pr.head_sha {
        github::prefetch_diffs(&[&now]);
    }
    Ok(now)
}

/// A PR Baton doesn't track, fetched by number with its diff, as someone else's PR would show.
/// Off the UI thread: it asks GitHub and may fetch the branch.
pub fn fetch_pr(number: u32) -> Result<Item, String> {
    if demo::on() {
        return Err("The demo has only its own PRs".into());
    }
    // The diff comes from GitHub beside the PR's own read, not from a fetch into the mirror,
    // which takes seconds on a big repo. Briefs and Ask fill the mirror when they need it.
    let (pr, patch) = std::thread::scope(|sc| {
        let d = sc.spawn(|| github::gh_api(&["pr", "diff", &number.to_string(), "-R", &repo()]).ok());
        (github::one(number), d.join().ok().flatten())
    });
    let pr = pr?;
    match patch {
        Some(p) if !db::has_diff(&pr) => _ = db::put_diff(&pr, &p),
        Some(_) => {}
        None => _ = github::prefetch_diffs(&[&pr]),
    }
    Ok(ball::other_item(&pr, Kind::Team))
}

pub fn load() -> Option<Snapshot> {
    db::import_legacy();
    serde_json::from_str(&db::kv("snapshot")?.0).ok()
}

/// Fetches everything, links threads, works out the ball, prefetches diffs, and writes the
/// snapshot. Only a complete sync replaces the snapshot on disk.
pub fn sync(log: &mut dyn FnMut(&str)) -> Result<Snapshot, String> {
    if demo::on() {
        let snap = demo::snapshot();
        db::set_kv("snapshot", &serde_json::to_string(&snap).map_err(|e| e.to_string())?)?;
        return Ok(snap);
    }
    if repo().is_empty() {
        return Err("Set the repository in Settings → Repository".into());
    }
    db::import_legacy();
    let started = Instant::now();
    let gh = github::fetch()?;
    log(&format!("github: {} mine, {} requested, {} team in {} ms", gh.mine.len(), gh.requested.len(), gh.team.len(), started.elapsed().as_millis()));

    let t = Instant::now();
    let all: Vec<&Pr> = gh.mine.iter().collect();
    let links = threads::link(&all);
    log(&format!("threads: linked {} of {} PRs in {} ms", links.iter().filter(|l| l.by.is_some()).count(), all.len(), t.elapsed().as_millis()));

    let mut items = ball::decide(&gh, links);
    items.sort_by_key(|i| i.pr.number);

    let t = Instant::now();
    let fetched = github::prefetch_diffs(&items.iter().map(|i| &i.pr).collect::<Vec<_>>());
    log(&format!("diffs: fetched {fetched} new in {} ms", t.elapsed().as_millis()));

    let snap = Snapshot {
        viewer: gh.viewer,
        synced_at: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        took_ms: started.elapsed().as_millis() as u64,
        items,
        members: gh.members,
    };
    db::set_kv("snapshot", &serde_json::to_string(&snap).map_err(|e| e.to_string())?)?;
    Ok(snap)
}

/// Runs `f` over `items` on up to `n` threads, keeping order.
pub(crate) fn par_map<T: Sync, R: Send>(items: &[T], n: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out: Vec<std::sync::Mutex<Option<R>>> = items.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..n.min(items.len()).max(1) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= items.len() {
                    break;
                }
                *out[i].lock().unwrap() = Some(f(&items[i]));
            });
        }
    });
    out.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pr_state_reads_old_snapshots_and_keeps_githubs_words() {
        // Older snapshots have no state, or "", and held only open PRs.
        let old: Pr = serde_json::from_str(r#"{"number": 1}"#).unwrap();
        let blank: Pr = serde_json::from_str(r#"{"number": 1, "state": ""}"#).unwrap();
        assert!(old.is_open() && blank.is_open());
        let mut p: Pr = serde_json::from_str(r#"{"number": 1, "state": "MERGED", "auto_merge": true}"#).unwrap();
        assert_eq!((p.state, p.ended()), (PrState::Merged, Some("Merged")));
        assert!(serde_json::to_string(&p).unwrap().contains(r#""state":"MERGED""#));
        // Ending a PR turns its auto-merge off: nothing is left to merge.
        p.state = PrState::Open;
        p.end(PrState::Closed);
        assert!(!p.auto_merge && !p.is_open());
    }
}
